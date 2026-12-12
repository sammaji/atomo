//! Disk-usage scans: what takes up the space under a folder.
//!
//! A provider may walk its own storage fast ([`Provider::usage`]: the local
//! disk walks by directory handles in parallel); every other provider is
//! walked through its listings ([`walk`]). Either way the walk never follows
//! symlinks, asks the [`UsageFilter`] before entering a directory (sensitive
//! locations, folders outside a plugin's grants), reports progress through
//! [`UsageProgress`] and stops when the scan is cancelled. The tree it
//! returns keeps entries down to [`UsageScan::depth`] levels; [`UsageTree::prune`]
//! then groups small children for display.
//!
//! [`Provider::usage`]: crate::Provider::usage

mod walk;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use atomo_protocol::{EntryKind, UsageNode};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{uri, Vfs, VfsError, VfsResult};

/// The name of a node grouping a parent's small children.
pub const OTHER: &str = "(other)";

/// What a scan may enter and count.
pub trait UsageFilter: Send + Sync {
    /// May the walk enter this directory (below the root)?
    fn enter(&self, dir: &Url) -> bool;

    /// Must every non-directory entry pass [`UsageFilter::admit`]? When
    /// false, everything inside an entered directory counts.
    fn per_entry(&self) -> bool {
        false
    }

    fn admit(&self, _entry: &Url) -> bool {
        true
    }
}

/// Enters everything.
pub struct NoFilter;

impl UsageFilter for NoFilter {
    fn enter(&self, _dir: &Url) -> bool {
        true
    }
}

/// Running totals of a scan, readable while it runs.
#[derive(Debug, Default)]
pub struct UsageProgress {
    scanned: AtomicU64,
    bytes: AtomicU64,
    errors: AtomicU64,
}

impl UsageProgress {
    pub fn add(&self, entries: u64, bytes: u64) {
        self.scanned.fetch_add(entries, Ordering::Relaxed);
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
    }

    pub fn error(&self) {
        self.errors.fetch_add(1, Ordering::Relaxed);
    }

    pub fn scanned(&self) -> u64 {
        self.scanned.load(Ordering::Relaxed)
    }

    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    pub fn errors(&self) -> u64 {
        self.errors.load(Ordering::Relaxed)
    }
}

/// One scan's parameters, shared with the provider walking it.
#[derive(Clone)]
pub struct UsageScan {
    /// Levels below the root kept as nodes; deeper entries only add to
    /// their ancestors' totals.
    pub depth: usize,
    pub filter: Arc<dyn UsageFilter>,
    pub progress: Arc<UsageProgress>,
    pub cancel: CancellationToken,
}

impl UsageScan {
    pub fn new(depth: usize, filter: Arc<dyn UsageFilter>, cancel: CancellationToken) -> Self {
        UsageScan {
            depth,
            filter,
            progress: Default::default(),
            cancel,
        }
    }
}

/// A scanned entry with its recursive totals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageTree {
    pub name: String,
    pub kind: EntryKind,
    /// Bytes, recursive.
    pub size: u64,
    /// Non-directory entries, recursive.
    pub count: u64,
    pub children: Vec<UsageTree>,
}

impl UsageTree {
    pub fn leaf(name: impl Into<String>, kind: EntryKind, size: u64) -> Self {
        UsageTree {
            name: name.into(),
            kind,
            size,
            count: u64::from(kind != EntryKind::Directory),
            children: Vec::new(),
        }
    }

    pub fn dir(name: impl Into<String>) -> Self {
        Self::leaf(name, EntryKind::Directory, 0)
    }

    /// Add a child's totals (keeping the child itself only when `keep`).
    pub fn absorb(&mut self, child: UsageTree, keep: bool) {
        self.size += child.size;
        self.count += child.count;
        if keep {
            self.children.push(child);
        }
    }

    /// The display tree: children sorted largest first, those smaller than
    /// `min_fraction` of their parent grouped into one [`OTHER`] node (when
    /// there are at least two).
    pub fn prune(self, uri: &Url, min_fraction: f64) -> UsageNode {
        let threshold = (self.size as f64 * min_fraction.clamp(0.0, 1.0)).ceil() as u64;
        let mut children = self.children;
        children.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        let small_from = children
            .iter()
            .position(|c| c.size < threshold)
            .unwrap_or(children.len());
        // A group of one would only hide the name.
        let small = if children.len() - small_from > 1 {
            children.split_off(small_from)
        } else {
            Vec::new()
        };
        let mut nodes: Vec<UsageNode> = children
            .into_iter()
            .map(|c| {
                let child_uri = uri::join(uri, &c.name).unwrap_or_else(|_| uri.clone());
                c.prune(&child_uri, min_fraction)
            })
            .collect();
        if !small.is_empty() {
            nodes.push(UsageNode {
                name: OTHER.into(),
                uri: uri.to_string(),
                kind: EntryKind::Special,
                size: small.iter().map(|c| c.size).sum::<u64>() as f64,
                count: small.iter().map(|c| c.count).sum::<u64>() as f64,
                children: Vec::new(),
            });
        }
        UsageNode {
            name: self.name,
            uri: uri.to_string(),
            kind: self.kind,
            size: self.size as f64,
            count: self.count as f64,
            children: nodes,
        }
    }
}

impl Vfs {
    /// Scan what takes up the space under `uri` (see the module docs).
    /// Runs in the caller's confinement, if any.
    pub async fn usage(
        self: &Arc<Self>,
        uri: impl AsRef<str>,
        scan: UsageScan,
    ) -> VfsResult<UsageTree> {
        let (provider, url) = self.resolve(uri.as_ref())?;
        let result = match provider.usage(&url, scan.clone()).await {
            Err(VfsError::Unsupported(_)) => walk::walk(self, &url, &scan).await,
            other => other,
        };
        if scan.cancel.is_cancelled() {
            return Err(VfsError::Cancelled);
        }
        result
    }
}

#[cfg(test)]
mod tests;
