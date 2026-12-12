//! The file-system provider contract.
//!
//! Providers receive **canonical** URIs of their own scheme, already
//! capability-checked and name-validated by the router; they never see a URI
//! the router has not resolved. Every method has a default that returns
//! [`VfsError::Unsupported`], so a read-only provider implements `list` and
//! `stat` (and `open_reader`) only.
//!
//! The trait is dyn-compatible: async methods return [`BoxFuture`]s. Blocking
//! providers (local disk) must do their work on blocking threads
//! (`tokio::task::spawn_blocking`), never on the async runtime.

use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::usage::{UsageScan, UsageTree};
use crate::{Capabilities, ChangeKind, Entry, VfsError, VfsResult};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Suggested entries per listing batch. The first batch should be smaller so
/// the first rows paint early.
pub const BATCH_SIZE: usize = 2048;
pub const FIRST_BATCH_SIZE: usize = 256;

/// Largest single read; larger requests are clamped (callers loop).
pub const MAX_READ: usize = 16 << 20;

/// One page of a streamed listing.
#[derive(Debug, Default)]
pub struct Batch {
    pub entries: Vec<Entry>,
    /// True on the last batch of the listing.
    pub done: bool,
}

pub type BatchSender = mpsc::Sender<Result<Batch, VfsError>>;
pub type BatchReceiver = mpsc::Receiver<Result<Batch, VfsError>>;

/// How [`Provider::open_writer`] treats an existing target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WriteMode {
    /// Fail with `already-exists` if the target exists, both when opening and
    /// when committing (never clobbers, even if the target appears meanwhile).
    #[default]
    CreateNew,
    /// Replace the target atomically on commit (a reader sees the old or the
    /// new content, never a mix). Replacing a directory fails `is-a-directory`.
    Overwrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WriteOptions {
    pub mode: WriteMode,
    /// Expected final size, for preallocation and progress. Advisory.
    pub size_hint: Option<u64>,
}

impl WriteOptions {
    pub fn create_new() -> Self {
        Self::default()
    }

    pub fn overwrite() -> Self {
        Self {
            mode: WriteMode::Overwrite,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CopyOptions {
    /// Replace an existing *file* at the target. Directories are never merged
    /// or replaced by `copy` (that is the operations engine's job).
    pub overwrite: bool,
    /// Copy directories with their contents.
    pub recursive: bool,
}

/// A random-access reader over one resource, opened by [`Provider::open_reader`].
pub trait FileReader: Send {
    /// The entry as of opening (size and version identify what is being read).
    fn entry(&self) -> &Entry;

    /// Up to `len` bytes at `offset` (clamped to [`MAX_READ`]); fewer at the
    /// end of the file, empty at or past it.
    fn read_at(&mut self, offset: u64, len: usize) -> BoxFuture<'_, VfsResult<Vec<u8>>>;
}

/// A streaming write that becomes visible only on [`FileWriter::commit`]
/// (temp file + rename for local disks). Dropping a writer without committing
/// aborts it (best effort; call [`FileWriter::abort`] to observe errors).
pub trait FileWriter: Send {
    /// Append `data` to what has been written so far.
    fn write(&mut self, data: Vec<u8>) -> BoxFuture<'_, VfsResult<()>>;

    /// Make the content visible at the target atomically; returns its entry.
    fn commit(self: Box<Self>) -> BoxFuture<'static, VfsResult<Entry>>;

    /// Discard everything written; the target is untouched.
    fn abort(self: Box<Self>) -> BoxFuture<'static, VfsResult<()>>;
}

/// What [`Provider::trash`] returns so a later [`Provider::restore`] can put
/// the item back. Serializable: the operations journal persists it for undo
/// across restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashRecord {
    /// Canonical URI the item was trashed from (and is restored to).
    pub original: String,
    /// Provider-private locator of the item in the trash (for the local
    /// provider: the trashed item's `file://` URI on macOS, the trash item id
    /// on Windows and freedesktop).
    pub token: String,
    /// Unix epoch milliseconds.
    pub trashed_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskUsage {
    /// Capacity of the volume in bytes.
    pub total: u64,
    /// Bytes available to this user (may be less than free space).
    pub available: u64,
}

/// One change in a directory. `name: None` means "anything may have changed"
/// (rescan the whole directory). Kinds are hints: consumers re-stat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VfsChange {
    /// Canonical URI of the directory whose children changed.
    pub dir: Url,
    /// [`crate::Vfs::key`] of `dir`; compare keys, not URIs.
    pub key: Arc<str>,
    pub name: Option<Box<str>>,
    pub kind: ChangeKind,
}

/// Where a provider's [`Provider::watch`] reports changes. Bound to the
/// watched directory; cheap to clone.
#[derive(Clone)]
pub struct ChangeSink {
    pub(crate) dir: Url,
    pub(crate) key: Arc<str>,
    pub(crate) tx: broadcast::Sender<VfsChange>,
}

impl ChangeSink {
    /// The watched directory (canonical).
    pub fn dir(&self) -> &Url {
        &self.dir
    }

    /// A direct child `name` changed. Invalid names are dropped.
    pub fn changed(&self, name: &str, kind: ChangeKind) {
        if crate::is_valid_name(name) {
            self.send(Some(name.into()), kind);
        }
    }

    /// Anything in the directory may have changed (event overflow, the
    /// directory itself was replaced…).
    pub fn rescan(&self) {
        self.send(None, ChangeKind::Rescan);
    }

    fn send(&self, name: Option<Box<str>>, kind: ChangeKind) {
        let _ = self.tx.send(VfsChange {
            dir: self.dir.clone(),
            key: self.key.clone(),
            name,
            kind,
        });
    }
}

/// Keeps a provider watch alive; dropping it stops watching.
pub type WatchGuard = Box<dyn Any + Send + Sync>;

/// A file-system provider. See the module docs for the rules.
// The default methods ignore their arguments; the names document the contract.
#[allow(unused_variables)]
pub trait Provider: Send + Sync + 'static {
    fn scheme(&self) -> &'static str;

    /// What this provider can do anywhere (reported by `vfs.providers`).
    fn capabilities(&self) -> Capabilities;

    /// What it can do at `uri` (per volume: case sensitivity, trash
    /// availability…). Defaults to [`Provider::capabilities`].
    fn volume_capabilities(&self, uri: &Url) -> Capabilities {
        self.capabilities()
    }

    /// Stream the children of `dir`. Must return immediately and do the work
    /// elsewhere. Send batches (the last with `done: true`) or one error. Stop
    /// when `cancel` fires or the receiver is dropped. Never materialize a
    /// huge directory before sending.
    fn list(&self, dir: &Url, tx: BatchSender, cancel: CancellationToken);

    /// Metadata of `uri` itself, without following a final symlink (`lstat`).
    fn stat<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Entry>>;

    /// The target of a symlink, as stored.
    fn read_link<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<String>> {
        unsupported("read_link")
    }

    fn open_reader<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Box<dyn FileReader>>> {
        unsupported("read")
    }

    /// Start a streaming write to `uri` (whose parent must exist).
    fn open_writer<'a>(
        &'a self,
        uri: &'a Url,
        options: WriteOptions,
    ) -> BoxFuture<'a, VfsResult<Box<dyn FileWriter>>> {
        unsupported("write")
    }

    /// Create one directory (the parent must exist; `already-exists` if taken).
    fn create_dir<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Entry>> {
        unsupported("create_dir")
    }

    /// Rename/move within the provider. With `overwrite: false` an existing
    /// target fails `already-exists` atomically (never a check-then-act race
    /// where the platform allows). A case-only rename of the same entry on a
    /// case-insensitive volume is not a conflict. Returns the target's entry.
    fn rename<'a>(
        &'a self,
        from: &'a Url,
        to: &'a Url,
        overwrite: bool,
    ) -> BoxFuture<'a, VfsResult<Entry>> {
        unsupported("rename")
    }

    /// Delete permanently. A non-empty directory needs `recursive`, which
    /// never follows symlinks and stops between entries when `cancel` fires.
    fn delete<'a>(
        &'a self,
        uri: &'a Url,
        recursive: bool,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, VfsResult<()>> {
        unsupported("delete")
    }

    /// Move to the provider's trash, returning what [`Provider::restore`] needs.
    fn trash<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<TrashRecord>> {
        unsupported("trash")
    }

    /// Put a trashed item back at `record.original`. Fails `already-exists`
    /// if something took its place, `not-found` if it left the trash.
    fn restore<'a>(&'a self, record: &'a TrashRecord) -> BoxFuture<'a, VfsResult<Entry>> {
        unsupported("restore")
    }

    /// Copy inside the provider (clone / reflink / server-side), only with
    /// [`Capabilities::SERVER_SIDE_COPY`]. The copy appears atomically at
    /// `to`; see [`CopyOptions`] for conflicts.
    fn copy<'a>(
        &'a self,
        from: &'a Url,
        to: &'a Url,
        options: CopyOptions,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, VfsResult<Entry>> {
        unsupported("copy")
    }

    /// Report changes to the direct children of `dir` (never recursive)
    /// until the guard is dropped. Only with [`Capabilities::WATCH`]. The
    /// router reference-counts watches; a provider sees one call per directory.
    fn watch(&self, dir: &Url, sink: ChangeSink) -> VfsResult<WatchGuard> {
        Err(VfsError::unsupported("watch"))
    }

    /// Walk the tree under `root` for a disk-usage scan, faster than its
    /// listings would (see [`crate::usage`]). Optional: on `unsupported` the
    /// router walks the listings instead.
    fn usage<'a>(&'a self, root: &'a Url, scan: UsageScan) -> BoxFuture<'a, VfsResult<UsageTree>> {
        unsupported("usage")
    }

    /// Space on the volume holding `uri`. Only with [`Capabilities::DISK_USAGE`].
    fn disk_usage<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<DiskUsage>> {
        unsupported("disk_usage")
    }
}

fn unsupported<'a, T: Send + 'a>(what: &'static str) -> BoxFuture<'a, VfsResult<T>> {
    Box::pin(std::future::ready(Err(VfsError::unsupported(what))))
}

/// Run blocking provider work off the async runtime, mapping a panic to `io`.
pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> VfsResult<T> + Send + 'static,
) -> VfsResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|e| Err(VfsError::Io(format!("provider task failed: {e}"))))
}
