//! Container providers: archives browsable as folders.
//!
//! `zip:file:///a/b.zip!/docs/readme.md` routes like any URI: the router
//! finds the provider registered for `zip`, which is a [`ContainerProvider`]
//! wrapping a backend (a WASM component, or anything implementing
//! [`ContainerBackend`]). The provider:
//!
//! - resolves the **outer** URI through the router and opens it as a
//!   random-access [`FileReader`] (the backend never gets a path, so it can
//!   read only the one file it was asked to open; nesting such as
//!   `zip:zip:file:///a.zip!/b.zip!/` is plain composition);
//! - validates inner paths before the backend sees them and entry names
//!   after, so a hostile archive cannot name `../` or an absolute path (the
//!   Zip Slip class is handled here and by the router, never by each format);
//! - keeps a small LRU of open archives keyed by the outer file's key and
//!   version (a changed outer file is reopened), bounded by [`MAX_OPEN`];
//! - derives entry versions from the outer version, so every cache keyed on
//!   versions (thumbnails, previews) invalidates when the archive changes;
//! - is read-only.
//!
//! Detection ("double-click a .zip enters it"): `vfs.containerFor {uri}` →
//! `{uri}` of the container root, or `null`, ranked over the
//! `atomo.vfs/containers` contributions whose scheme has a registered
//! provider ([`container_for`]).

use std::sync::Arc;

use percent_encoding::percent_decode_str;
use url::Url;

use crate::provider::{BoxFuture, FileReader};
use crate::{uri, Entry, Vfs, VfsError, VfsResult};

mod detect;
mod provider;

pub(crate) use detect::register_methods;
pub use detect::{container_for, specs, ContainerSpec};
pub use provider::ContainerProvider;

/// The extension point container formats are contributed to.
pub const CONTAINERS_POINT: &str = "atomo.vfs/containers";
/// Open archives kept per container scheme.
pub const MAX_OPEN: usize = 8;
/// Entries one listing may return; beyond it the listing fails (bomb guard).
pub const MAX_LIST_ENTRIES: usize = 1 << 20;

/// What a backend gets to open: the outer file, by reader only.
pub struct OuterFile {
    /// Canonical URI of the outer file (for messages and attribution only).
    pub uri: Url,
    pub entry: Entry,
    pub reader: Box<dyn FileReader>,
}

/// A container format implementation.
pub trait ContainerBackend: Send + Sync + 'static {
    fn open(&self, outer: OuterFile) -> BoxFuture<'_, VfsResult<Arc<dyn Archive>>>;
}

/// Entries of a listing in progress.
pub trait EntryCursor: Send {
    /// Up to `max` more entries; empty when done.
    fn next(&mut self, max: usize) -> BoxFuture<'_, VfsResult<Vec<Entry>>>;
}

/// One open container. Inner paths are `/`-separated, decoded, absolute
/// (`/` is the root) and already validated.
pub trait Archive: Send + Sync + 'static {
    fn list<'a>(&'a self, inner_dir: &'a str) -> BoxFuture<'a, VfsResult<Box<dyn EntryCursor>>>;
    fn stat<'a>(&'a self, inner_path: &'a str) -> BoxFuture<'a, VfsResult<Entry>>;
    /// Up to `len` bytes at `offset`; fewer at the end, empty past it.
    fn read<'a>(
        &'a self,
        inner_path: &'a str,
        offset: u64,
        len: usize,
    ) -> BoxFuture<'a, VfsResult<Vec<u8>>>;

    /// False once the archive can no longer serve (its backend instance
    /// died): the provider drops it and reopens on next use.
    fn is_alive(&self) -> bool {
        true
    }
}

/// Register `backend` as the provider for container `scheme`, replacing any.
pub fn register(vfs: &Arc<Vfs>, scheme: &str, backend: Arc<dyn ContainerBackend>) {
    vfs.register(Arc::new(ContainerProvider::new(vfs, scheme, backend)));
}

/// The decoded inner path of a container URI (`/` for the root), each
/// segment validated with the host's name rules.
pub fn inner_path(url: &Url) -> VfsResult<(Url, String)> {
    let parts = uri::split_container(url)
        .ok_or_else(|| VfsError::InvalidUri(format!("{url}: not a container URI")))?;
    let outer = Url::parse(parts.outer).map_err(|e| VfsError::InvalidUri(e.to_string()))?;
    let mut inner = String::new();
    for seg in parts.inner.split('/').filter(|s| !s.is_empty()) {
        let name = percent_decode_str(seg)
            .decode_utf8()
            .map_err(|_| VfsError::InvalidUri(format!("{url}: inner path is not UTF-8")))?;
        uri::validate_name(&name)?;
        inner.push('/');
        inner.push_str(&name);
    }
    if inner.is_empty() {
        inner.push('/');
    }
    Ok((outer, inner))
}

#[cfg(test)]
mod tests;
