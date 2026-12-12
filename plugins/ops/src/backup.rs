//! The backup store: snapshots of files that a `replace` overwrites on
//! providers without a trash, so the replace can be undone.
//!
//! Snapshots are files under `<data dir>/backups/` (or rows in the in-memory
//! journal when there is no data directory), indexed in `journal.db`. The
//! store is capped (`ops.backupStoreMaxBytes`): the oldest snapshots are
//! evicted first, after which undoing their replace fails `not_found`. A file
//! larger than the whole cap is never overwritten this way
//! (`backupTooLarge`): the replace is refused instead.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use atomo_kernel::{ErrorCode, KernelError, KernelResult};
use atomo_vfs::{Entry, Vfs, WriteOptions, MAX_READ};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use crate::journal::{now_ms, Journal};

/// Bytes per chunk read or written.
const CHUNK: usize = 1 << 20;

pub(crate) struct Backups {
    dir: Option<PathBuf>,
    journal: Journal,
    counter: AtomicU64,
}

fn io_error(e: std::io::Error) -> KernelError {
    KernelError::new(ErrorCode::Io, format!("the backup store failed: {e}"))
}

impl Backups {
    pub fn new(dir: Option<PathBuf>, journal: Journal) -> Self {
        Backups {
            dir,
            journal,
            counter: AtomicU64::new(0),
        }
    }

    /// Snapshot the file at `uri`; returns the backup ID.
    pub async fn snapshot(
        &self,
        vfs: &Vfs,
        uri: &str,
        max_bytes: u64,
        cancel: &CancellationToken,
    ) -> KernelResult<String> {
        let mut reader = vfs.open_reader(uri).await?;
        let size = reader.entry().size;
        if size > max_bytes {
            return Err(KernelError::new(
                "backupTooLarge",
                format!("{uri} ({size} bytes) is larger than the backup store ({max_bytes} bytes), so replacing it could not be undone; it was not replaced"),
            ));
        }
        self.evict(max_bytes.saturating_sub(size))?;
        let id = format!(
            "{:x}-{:x}",
            now_ms(),
            self.counter.fetch_add(1, Ordering::Relaxed)
        );
        let mut mem = Vec::new();
        let mut file = match &self.dir {
            Some(dir) => {
                tokio::fs::create_dir_all(dir).await.map_err(io_error)?;
                Some(
                    tokio::fs::File::create(dir.join(&id))
                        .await
                        .map_err(io_error)?,
                )
            }
            None => None,
        };
        let mut offset = 0u64;
        loop {
            if cancel.is_cancelled() {
                self.discard_file(&id).await;
                return Err(atomo_vfs::VfsError::Cancelled.into());
            }
            let chunk = reader.read_at(offset, CHUNK.min(MAX_READ)).await?;
            if chunk.is_empty() {
                break;
            }
            offset += chunk.len() as u64;
            match &mut file {
                Some(f) => f.write_all(&chunk).await.map_err(io_error)?,
                None => mem.extend_from_slice(&chunk),
            }
        }
        if let Some(mut f) = file {
            f.flush().await.map_err(io_error)?;
            f.sync_all().await.map_err(io_error)?;
        }
        self.journal.add_backup(
            &id,
            uri,
            offset,
            if self.dir.is_some() { None } else { Some(&mem) },
        )?;
        Ok(id)
    }

    /// Write backup `id` to `uri` (which must not exist), atomically.
    pub async fn restore(&self, vfs: &Vfs, id: &str, uri: &str) -> KernelResult<Entry> {
        let (size, data) = self.journal.backup_data(id)?.ok_or_else(|| {
            KernelError::not_found(format!(
                "the backup of {uri} was evicted from the backup store"
            ))
        })?;
        let mut writer = vfs
            .open_writer(
                uri,
                WriteOptions {
                    size_hint: Some(size),
                    ..WriteOptions::create_new()
                },
            )
            .await?;
        match (data, &self.dir) {
            (Some(data), _) => writer.write(data).await?,
            (None, Some(dir)) => {
                let mut f = tokio::fs::File::open(dir.join(id))
                    .await
                    .map_err(io_error)?;
                loop {
                    let mut buf = vec![0; CHUNK];
                    let n = f.read(&mut buf).await.map_err(io_error)?;
                    if n == 0 {
                        break;
                    }
                    buf.truncate(n);
                    writer.write(buf).await?;
                }
            }
            (None, None) => {
                return Err(KernelError::not_found(format!(
                    "the backup of {uri} has no data"
                )))
            }
        }
        let entry = writer.commit().await?;
        self.remove(id).await?;
        Ok(entry)
    }

    /// Evict oldest snapshots until at most `budget` bytes are used.
    fn evict(&self, budget: u64) -> KernelResult<()> {
        let all = self.journal.backups()?;
        let mut used: u64 = all.iter().map(|(_, s)| s).sum();
        for (id, size) in all {
            if used <= budget {
                break;
            }
            if let Some(dir) = &self.dir {
                let _ = std::fs::remove_file(dir.join(&id));
            }
            self.journal.remove_backup(&id)?;
            used -= size;
        }
        Ok(())
    }

    async fn remove(&self, id: &str) -> KernelResult<()> {
        self.discard_file(id).await;
        self.journal.remove_backup(id)
    }

    async fn discard_file(&self, id: &str) {
        if let Some(dir) = &self.dir {
            let _ = tokio::fs::remove_file(dir.join(id)).await;
        }
    }

    pub fn used(&self) -> KernelResult<u64> {
        Ok(self.journal.backups()?.iter().map(|(_, s)| s).sum())
    }
}
