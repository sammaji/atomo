//! The primitive effects of each [`Action`], and the streamed transfer
//! used across providers.

use atomo_kernel::{KernelError, KernelResult};
use atomo_vfs::{uri, Capabilities, CopyOptions, VfsError, WriteMode, WriteOptions, MAX_READ};
use tokio_util::sync::CancellationToken;

use super::job::JobCell;
use super::Engine;
use crate::model::{Action, Strategy};

/// Bytes per streamed chunk (bounded memory per transfer).
const CHUNK: usize = 1 << 20;

impl Engine {
    /// The effect; returns its inverse (execution order) and whether bytes
    /// were already counted while streaming.
    pub(super) async fn effect(
        &self,
        job: &JobCell,
        action: &Action,
        overwrite: bool,
    ) -> KernelResult<(Vec<Action>, bool)> {
        let vfs = &self.vfs;
        let cancel = &job.cancel;
        Ok(match action {
            Action::CreateDir { uri, scaffold } => {
                vfs.create_dir(uri).await?;
                let inverse = if *scaffold {
                    Action::RemoveDirIfEmpty { uri: uri.clone() }
                } else {
                    Action::Trash { uri: uri.clone() }
                };
                (vec![inverse], false)
            }
            Action::CreateFile { uri, content } => {
                let data = content.clone().unwrap_or_default().into_bytes();
                vfs.write(uri, data, WriteOptions::create_new()).await?;
                (vec![Action::Trash { uri: uri.clone() }], false)
            }
            Action::Copy {
                from,
                to,
                strategy,
                recursive,
            } => {
                let streamed = match strategy {
                    Strategy::ServerCopy => {
                        vfs.copy(
                            from,
                            to,
                            CopyOptions {
                                overwrite,
                                recursive: *recursive,
                            },
                            cancel,
                        )
                        .await?;
                        false
                    }
                    Strategy::Stream | Strategy::Rename => {
                        self.stream(job, from, to, overwrite).await?;
                        true
                    }
                };
                (vec![Action::Trash { uri: to.clone() }], streamed)
            }
            Action::Move { from, to, strategy } => {
                let streamed = match strategy {
                    Strategy::Rename => {
                        vfs.rename(from, to, overwrite).await?;
                        false
                    }
                    Strategy::ServerCopy | Strategy::Stream => {
                        self.stream(job, from, to, overwrite).await?;
                        // Verify the copy before the source goes away.
                        let (a, b) = (vfs.stat(from).await?, vfs.stat(to).await?);
                        if !a.size_unknown && a.size != b.size {
                            return Err(KernelError::new(
                                "io",
                                format!(
                                    "the copy of {from} is incomplete ({} of {} bytes); the original was kept",
                                    b.size, a.size
                                ),
                            ));
                        }
                        if let Err(e) = vfs.delete(from, false, cancel).await {
                            // Keep one copy, not two: drop the new one
                            // unless it overwrote something.
                            if !overwrite {
                                let _ = vfs.delete(to, false, &CancellationToken::new()).await;
                            }
                            return Err(e.into());
                        }
                        true
                    }
                };
                let back = if uri::canonicalize(from)?.scheme() == uri::canonicalize(to)?.scheme()
                    && vfs.capabilities(to)?.contains(Capabilities::RENAME)
                {
                    Strategy::Rename
                } else {
                    Strategy::Stream
                };
                (
                    vec![Action::Move {
                        from: to.clone(),
                        to: from.clone(),
                        strategy: back,
                    }],
                    streamed,
                )
            }
            Action::Trash { uri } => {
                let record = vfs.trash(uri).await?;
                (
                    vec![Action::Restore {
                        record: record.into(),
                    }],
                    false,
                )
            }
            Action::Delete { uri, recursive } => {
                vfs.delete(uri, *recursive, cancel).await?;
                (vec![], false)
            }
            Action::Restore { record } => {
                vfs.restore(&record.into()).await?;
                (
                    vec![Action::Trash {
                        uri: record.original.clone(),
                    }],
                    false,
                )
            }
            Action::RemoveDirIfEmpty { uri } => match vfs.delete(uri, false, cancel).await {
                Ok(()) => (
                    vec![Action::CreateDir {
                        uri: uri.clone(),
                        scaffold: true,
                    }],
                    false,
                ),
                Err(VfsError::NotEmpty(_) | VfsError::NotFound(_)) => (vec![], false),
                Err(e) => return Err(e.into()),
            },
            Action::RestoreBackup { uri, backup } => {
                self.backups.restore(vfs, backup, uri).await?;
                (vec![Action::Trash { uri: uri.clone() }], false)
            }
        })
    }

    /// Chunked copy into an atomic writer: nothing appears at `to` unless
    /// every byte arrived (cancel/pause between chunks; abort on failure).
    async fn stream(
        &self,
        job: &JobCell,
        from: &str,
        to: &str,
        overwrite: bool,
    ) -> KernelResult<()> {
        let mut reader = self.vfs.open_reader(from).await?;
        let size = reader.entry().size;
        let size_known = !reader.entry().size_unknown;
        let mut writer = self
            .vfs
            .open_writer(
                to,
                WriteOptions {
                    mode: if overwrite {
                        WriteMode::Overwrite
                    } else {
                        WriteMode::CreateNew
                    },
                    size_hint: size_known.then_some(size),
                },
            )
            .await?;
        let mut offset = 0u64;
        let copied: KernelResult<()> = async {
            loop {
                self.checkpoint(job).await?;
                let chunk = reader.read_at(offset, CHUNK.min(MAX_READ)).await?;
                if chunk.is_empty() {
                    return Ok(());
                }
                let n = chunk.len() as u64;
                writer.write(chunk).await?;
                offset += n;
                job.add_bytes(n, true);
            }
        }
        .await;
        if let Err(e) = copied {
            let _ = writer.abort().await;
            job.add_bytes(offset, false);
            return Err(e);
        }
        let entry = match writer.commit().await {
            Ok(e) => e,
            Err(e) => {
                job.add_bytes(offset, false);
                return Err(e.into());
            }
        };
        if entry.size != offset || (size_known && offset != size) {
            if !overwrite {
                let _ = self.vfs.delete(to, false, &CancellationToken::new()).await;
            }
            job.add_bytes(offset, false);
            return Err(KernelError::new(
                "io",
                format!(
                    "the copy to {to} is incomplete ({} of {size} bytes were written)",
                    entry.size
                ),
            ));
        }
        Ok(())
    }
}
