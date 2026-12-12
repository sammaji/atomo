//! The provider that serves one container scheme over a [`ContainerBackend`].

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};

use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;
use url::Url;

use super::{inner_path, Archive, ContainerBackend, OuterFile, MAX_LIST_ENTRIES, MAX_OPEN};
use crate::provider::{BatchSender, BoxFuture, FileReader, Provider};
use crate::{
    uri, version_of, Batch, Capabilities, Entry, EntryKind, Vfs, VfsError, VfsResult, BATCH_SIZE,
    FIRST_BATCH_SIZE,
};

type Slot = Arc<tokio::sync::OnceCell<Arc<dyn Archive>>>;

struct OpenEntry {
    /// `Vfs::key` of the outer file.
    outer: String,
    version: u64,
    slot: Slot,
}

/// A [`Provider`] for one container scheme over a [`ContainerBackend`].
pub struct ContainerProvider(Arc<Shared>);

struct Shared {
    scheme: &'static str,
    vfs: Weak<Vfs>,
    backend: Arc<dyn ContainerBackend>,
    /// Most recently used last.
    open: Mutex<Vec<OpenEntry>>,
}

/// Scheme names live as long as the process (`Provider::scheme` is
/// `&'static str`); intern them so re-registering doesn't leak.
fn intern(scheme: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let mut names = NAMES.get_or_init(Default::default).lock();
    names
        .entry(scheme.to_owned())
        .or_insert_with(|| Box::leak(scheme.to_owned().into_boxed_str()))
}

impl Shared {
    fn vfs(&self) -> VfsResult<Arc<Vfs>> {
        self.vfs
            .upgrade()
            .ok_or_else(|| VfsError::Unavailable("the VFS is shutting down".into()))
    }

    /// The open archive for `outer` (opened on first use), and its version.
    async fn archive(&self, outer: &Url) -> VfsResult<(Arc<dyn Archive>, Entry)> {
        let vfs = self.vfs()?;
        let entry = vfs.stat(outer).await?;
        if entry.kind != EntryKind::File {
            return Err(VfsError::NotADirectory(format!(
                "{outer} is not a file, so it can't be opened as a `{}` container",
                self.scheme
            )));
        }
        let key = vfs.key(outer)?;
        let slot = {
            let mut open = self.open.lock();
            open.retain(|o| {
                o.outer != key
                    || (o.version == entry.version && o.slot.get().is_none_or(|a| a.is_alive()))
            });
            match open.iter().position(|o| o.outer == key) {
                Some(i) => {
                    let e = open.remove(i);
                    let slot = e.slot.clone();
                    open.push(e);
                    slot
                }
                None => {
                    let slot: Slot = Default::default();
                    open.push(OpenEntry {
                        outer: key.clone(),
                        version: entry.version,
                        slot: slot.clone(),
                    });
                    let excess = open.len().saturating_sub(MAX_OPEN);
                    open.drain(..excess);
                    slot
                }
            }
        };
        let result = slot
            .get_or_try_init(|| async {
                let reader = vfs.open_reader(outer).await?;
                self.backend
                    .open(OuterFile {
                        uri: outer.clone(),
                        entry: entry.clone(),
                        reader,
                    })
                    .await
            })
            .await
            .cloned();
        match result {
            Ok(a) => Ok((a, entry)),
            Err(e) => {
                // Failures are not cached here (the backend has its own
                // poison-pill policy); the next call retries.
                self.forget(&key);
                Err(e)
            }
        }
    }

    fn forget(&self, outer_key: &str) {
        self.open.lock().retain(|o| o.outer != outer_key);
    }

    async fn list(&self, dir: &Url, tx: &BatchSender, cancel: &CancellationToken) -> VfsResult<()> {
        let (outer_url, inner) = inner_path(dir)?;
        let (archive, outer) = self.archive(&outer_url).await?;
        let mut cursor = archive.list(&inner).await?;
        let mut sent = 0usize;
        let mut max = FIRST_BATCH_SIZE;
        loop {
            if cancel.is_cancelled() {
                return Ok(());
            }
            let entries = cursor.next(max).await?;
            let done = entries.is_empty();
            sent += entries.len();
            if sent > MAX_LIST_ENTRIES {
                return Err(VfsError::Io(format!(
                    "{dir} has more than {MAX_LIST_ENTRIES} entries"
                )));
            }
            let entries = entries.into_iter().map(|e| adopt(e, &outer)).collect();
            if tx.send(Ok(Batch { entries, done })).await.is_err() || done {
                return Ok(());
            }
            max = BATCH_SIZE;
        }
    }
}

impl ContainerProvider {
    pub(super) fn new(vfs: &Arc<Vfs>, scheme: &str, backend: Arc<dyn ContainerBackend>) -> Self {
        ContainerProvider(Arc::new(Shared {
            scheme: intern(scheme),
            vfs: Arc::downgrade(vfs),
            backend,
            open: Mutex::new(Vec::new()),
        }))
    }
}

/// Bind an inner entry to its archive: versions follow the outer file.
fn adopt(mut e: Entry, outer: &Entry) -> Entry {
    e.version = version_of(&[outer.version, e.version]);
    e
}

fn root_entry(outer_url: &Url, outer: &Entry) -> Entry {
    Entry {
        name: uri::file_name(outer_url).unwrap_or_default().into(),
        kind: EntryKind::Directory,
        size: 0,
        modified_ms: outer.modified_ms,
        created_ms: outer.created_ms,
        version: version_of(&[outer.version, 0x0d1e]),
        readonly: true,
        ..Entry::default()
    }
}

impl Provider for ContainerProvider {
    fn scheme(&self) -> &'static str {
        self.0.scheme
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::NONE
    }

    fn list(&self, dir: &Url, tx: BatchSender, cancel: CancellationToken) {
        let this = self.0.clone();
        let dir = dir.clone();
        tokio::spawn(async move {
            let result = this.list(&dir, &tx, &cancel).await;
            if let Err(e) = result {
                let _ = tx.send(Err(e)).await;
            }
        });
    }

    fn stat<'a>(&'a self, url: &'a Url) -> BoxFuture<'a, VfsResult<Entry>> {
        Box::pin(async move {
            let (outer_url, inner) = inner_path(url)?;
            let (archive, outer) = self.0.archive(&outer_url).await?;
            if inner == "/" {
                return Ok(root_entry(&outer_url, &outer));
            }
            let mut e = archive.stat(&inner).await?;
            // The name is ours: the last segment of the validated inner path.
            e.name = inner.rsplit('/').next().unwrap_or_default().into();
            Ok(adopt(e, &outer))
        })
    }

    fn open_reader<'a>(&'a self, url: &'a Url) -> BoxFuture<'a, VfsResult<Box<dyn FileReader>>> {
        Box::pin(async move {
            let (outer_url, inner) = inner_path(url)?;
            let (archive, outer) = self.0.archive(&outer_url).await?;
            if inner == "/" {
                return Err(VfsError::IsADirectory(url.to_string()));
            }
            let mut entry = archive.stat(&inner).await?;
            if entry.kind == EntryKind::Directory {
                return Err(VfsError::IsADirectory(url.to_string()));
            }
            entry.name = inner.rsplit('/').next().unwrap_or_default().into();
            Ok(Box::new(InnerReader {
                archive,
                inner,
                entry: adopt(entry, &outer),
            }) as Box<dyn FileReader>)
        })
    }
}

struct InnerReader {
    archive: Arc<dyn Archive>,
    inner: String,
    entry: Entry,
}

impl FileReader for InnerReader {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn read_at(&mut self, offset: u64, len: usize) -> BoxFuture<'_, VfsResult<Vec<u8>>> {
        Box::pin(async move {
            let len = len.min(crate::MAX_READ);
            self.archive.read(&self.inner, offset, len).await
        })
    }
}
