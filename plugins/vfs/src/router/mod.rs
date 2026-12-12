//! The router: scheme → provider, canonicalization, capability checks, name
//! validation, change notifications and reference-counted watches.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::RwLock;
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::provider::{BatchReceiver, DiskUsage, FileReader, Provider, VfsChange, MAX_READ};
use crate::{uri, Batch, Capabilities, ChangeKind, Entry, VfsError, VfsResult};

mod mutate;
mod watch;
mod writer;

pub use watch::WatchToken;
use watch::Watches;
pub use writer::VfsWriter;

/// Capacity of the change broadcast. A subscriber that falls this far behind
/// gets `Lagged` and must treat everything it shows as stale (rescan).
pub const CHANGE_CAPACITY: usize = 16 * 1024;

/// The `atomo.vfs` service: every file-system call goes through it.
///
/// All methods accept anything string-like (`&str`, `String`, `&Url`) and
/// canonicalize it first; results carry canonical URIs.
pub struct Vfs {
    providers: RwLock<HashMap<&'static str, Arc<dyn Provider>>>,
    changes: broadcast::Sender<VfsChange>,
    watches: Watches,
}

impl Default for Vfs {
    fn default() -> Self {
        Self::new()
    }
}

impl Vfs {
    pub fn new() -> Self {
        Self {
            providers: Default::default(),
            changes: broadcast::channel(CHANGE_CAPACITY).0,
            watches: Default::default(),
        }
    }

    /// Register (or replace) the provider for its scheme.
    pub fn register(&self, provider: Arc<dyn Provider>) {
        self.providers.write().insert(provider.scheme(), provider);
    }

    pub fn unregister(&self, scheme: &str) {
        self.providers.write().remove(scheme);
    }

    pub fn provider(&self, scheme: &str) -> Option<Arc<dyn Provider>> {
        self.providers.read().get(scheme).cloned()
    }

    /// Registered schemes with their provider-wide capabilities.
    pub fn providers(&self) -> Vec<(&'static str, Capabilities)> {
        let mut out: Vec<_> = self
            .providers
            .read()
            .iter()
            .map(|(s, p)| (*s, p.capabilities()))
            .collect();
        out.sort_by_key(|(s, _)| *s);
        out
    }

    pub(crate) fn resolve(&self, uri: &str) -> VfsResult<(Arc<dyn Provider>, Url)> {
        let url = uri::canonicalize(uri)?;
        let provider = self
            .provider(url.scheme())
            .ok_or_else(|| VfsError::NoProvider(url.scheme().to_owned()))?;
        Ok((provider, url))
    }

    fn require(p: &dyn Provider, cap: Capabilities, what: &str) -> VfsResult<()> {
        if p.capabilities().contains(cap) {
            Ok(())
        } else {
            Err(VfsError::Unsupported(format!(
                "the `{}` provider does not support {what}",
                p.scheme()
            )))
        }
    }

    /// The canonical form of `uri` (see [`crate::uri`]).
    pub fn canonicalize(&self, uri: impl AsRef<str>) -> VfsResult<Url> {
        uri::canonicalize(uri.as_ref())
    }

    /// Capabilities at `uri` (the volume's, which may be narrower).
    pub fn capabilities(&self, uri: impl AsRef<str>) -> VfsResult<Capabilities> {
        let (p, url) = self.resolve(uri.as_ref())?;
        let caps = p.volume_capabilities(&url);
        // Confined callers stream copies instead, so every child is checked
        // against the confinement; a provider-side copy would bypass it.
        Ok(match crate::scoped::confinement() {
            Some(_) => caps.without(Capabilities::SERVER_SIDE_COPY),
            None => caps,
        })
    }

    /// The equality / cache key of `uri` ([`uri::key`]), case-folded when its
    /// volume is case-insensitive. Unknown schemes are case-sensitive.
    pub fn key(&self, uri: impl AsRef<str>) -> VfsResult<String> {
        let url = uri::canonicalize(uri.as_ref())?;
        Ok(self.key_of(&url).to_string())
    }

    /// Do `a` and `b` name the same resource?
    pub fn same(&self, a: impl AsRef<str>, b: impl AsRef<str>) -> bool {
        matches!((self.key(a), self.key(b)), (Ok(a), Ok(b)) if a == b)
    }

    fn key_of(&self, url: &Url) -> Arc<str> {
        let ci = self.provider(url.scheme()).is_some_and(|p| {
            p.volume_capabilities(url)
                .contains(Capabilities::CASE_INSENSITIVE)
        });
        uri::key(url, ci).into()
    }

    /// Stream the children of `dir` in batches. Names are validated here; a
    /// provider's invalid names (`..`, separators…) never reach the caller.
    pub fn list(
        &self,
        dir: impl AsRef<str>,
        cancel: CancellationToken,
    ) -> VfsResult<BatchReceiver> {
        let (provider, url) = self.resolve(dir.as_ref())?;
        let (provider_tx, mut provider_rx) = mpsc::channel(4);
        let (tx, rx) = mpsc::channel(4);
        provider.list(&url, provider_tx, cancel.clone());
        tokio::spawn(async move {
            while let Some(msg) = provider_rx.recv().await {
                let msg = msg.map(|mut batch: Batch| {
                    batch.entries.retain(|e| uri::is_valid_name(&e.name));
                    batch
                });
                if tx.send(msg).await.is_err() || cancel.is_cancelled() {
                    break;
                }
            }
        });
        Ok(rx)
    }

    /// Every child of `dir`. Materializes the listing: for small directories
    /// and tests; use [`Vfs::list`] for anything user-sized.
    pub async fn list_all(&self, dir: impl AsRef<str>) -> VfsResult<Vec<Entry>> {
        let cancel = CancellationToken::new();
        let _cancel_on_drop = cancel.clone().drop_guard();
        let mut rx = self.list(dir, cancel)?;
        let mut all = Vec::new();
        while let Some(batch) = rx.recv().await {
            let batch = batch?;
            all.extend(batch.entries);
            if batch.done {
                break;
            }
        }
        Ok(all)
    }

    /// `lstat` of `uri`.
    pub async fn stat(&self, uri: impl AsRef<str>) -> VfsResult<Entry> {
        let (p, url) = self.resolve(uri.as_ref())?;
        p.stat(&url).await
    }

    /// `Ok(false)` on `not-found`; other errors propagate.
    pub async fn exists(&self, uri: impl AsRef<str>) -> VfsResult<bool> {
        match self.stat(uri).await {
            Ok(_) => Ok(true),
            Err(VfsError::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub async fn read_link(&self, uri: impl AsRef<str>) -> VfsResult<String> {
        let (p, url) = self.resolve(uri.as_ref())?;
        Self::require(&*p, Capabilities::SYMLINKS, "reading symlinks")?;
        p.read_link(&url).await
    }

    pub async fn open_reader(&self, uri: impl AsRef<str>) -> VfsResult<Box<dyn FileReader>> {
        let (p, url) = self.resolve(uri.as_ref())?;
        p.open_reader(&url).await
    }

    /// Up to `len` bytes at `offset` (clamped to [`MAX_READ`]).
    pub async fn read(&self, uri: impl AsRef<str>, offset: u64, len: usize) -> VfsResult<Vec<u8>> {
        self.open_reader(uri)
            .await?
            .read_at(offset, len.min(MAX_READ))
            .await
    }

    /// The whole content, failing `too-large` if it is larger than `limit` bytes.
    pub async fn read_to_end(&self, uri: impl AsRef<str>, limit: usize) -> VfsResult<Vec<u8>> {
        let uri = uri.as_ref();
        let mut reader = self.open_reader(uri).await?;
        let mut out = Vec::new();
        loop {
            let want = (limit + 1).saturating_sub(out.len()).min(MAX_READ);
            let chunk = reader.read_at(out.len() as u64, want).await?;
            if chunk.is_empty() {
                return Ok(out);
            }
            out.extend_from_slice(&chunk);
            if out.len() > limit {
                return Err(VfsError::TooLarge(format!(
                    "{uri} is larger than {limit} bytes"
                )));
            }
        }
    }

    pub async fn disk_usage(&self, uri: impl AsRef<str>) -> VfsResult<DiskUsage> {
        let (p, url) = self.resolve(uri.as_ref())?;
        Self::require(&*p, Capabilities::DISK_USAGE, "reporting free space")?;
        p.disk_usage(&url).await
    }

    /// Subscribe to every change: router mutations (for all providers) and
    /// native watches. Filter by [`VfsChange::key`]. On `Lagged`, rescan.
    pub fn changes(&self) -> broadcast::Receiver<VfsChange> {
        self.changes.subscribe()
    }

    /// Report a change made outside the router (e.g. by a process this app
    /// spawned), for providers without native watching.
    pub fn publish_change(&self, uri: impl AsRef<str>, kind: ChangeKind) -> VfsResult<()> {
        let url = uri::canonicalize(uri.as_ref())?;
        self.publish(self.change_for(&url, kind));
        Ok(())
    }

    /// The change record for `child` (in its parent's terms).
    fn change_for(&self, child: &Url, kind: ChangeKind) -> Option<VfsChange> {
        let dir = uri::parent(child)?;
        Some(VfsChange {
            key: self.key_of(&dir),
            dir,
            name: uri::file_name(child).map(Into::into),
            kind,
        })
    }

    fn publish(&self, change: Option<VfsChange>) {
        if let Some(c) = change {
            let _ = self.changes.send(c);
        }
    }
}
