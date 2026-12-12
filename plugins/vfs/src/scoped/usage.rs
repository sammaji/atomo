//! Disk-usage scans in a principal's scope.

use std::sync::Arc;

use atomo_kernel::{Broker, Principal};
use tokio_util::sync::CancellationToken;
use url::Url;

use super::ScopedVfs;
use crate::rights::{FsRights, FS_READ};
use crate::usage::{UsageFilter, UsageScan, UsageTree};
use crate::{uri, Access, VfsResult};

/// Never into a sensitive location; for a principal whose grants do not
/// cover the whole root as a tree, only what it may read.
struct ScopedFilter {
    broker: Broker,
    principal: Principal,
    trusted: bool,
    per_entry: bool,
}

impl UsageFilter for ScopedFilter {
    fn enter(&self, dir: &Url) -> bool {
        if self.trusted {
            self.broker.sensitive(FS_READ, dir.as_str()).is_none()
        } else {
            self.broker.allows(&self.principal, FS_READ, dir.as_str())
        }
    }

    fn per_entry(&self) -> bool {
        self.per_entry
    }

    fn admit(&self, entry: &Url) -> bool {
        self.broker.allows(&self.principal, FS_READ, entry.as_str())
    }
}

impl ScopedVfs {
    /// A scan of `root` as this principal may see it, keeping `depth` levels.
    pub fn usage_scan(&self, root: &Url, depth: usize, cancel: CancellationToken) -> UsageScan {
        let trusted = self.is_unrestricted();
        // Checking every file is only needed when a glob (which skips hidden
        // names, or matches some extensions) is what lets the principal in.
        let per_entry = !trusted && {
            let rights = FsRights::new(self.vfs.clone(), Default::default());
            !self
                .broker
                .scopes(&self.principal, FS_READ)
                .unwrap_or_default()
                .iter()
                .any(|s| rights.covers_subtree(s, root.as_str()))
        };
        let filter = ScopedFilter {
            broker: self.broker.clone(),
            principal: self.principal.clone(),
            trusted,
            per_entry,
        };
        UsageScan::new(depth, Arc::new(filter), cancel)
    }

    /// Scan what takes up the space under `root` (needs `fs.read` on it).
    pub async fn usage(&self, root: impl AsRef<str>, scan: UsageScan) -> VfsResult<UsageTree> {
        let root = uri::canonicalize(root.as_ref())?;
        self.authorize(Access::Read, &[root.as_str()]).await?;
        self.confine(self.vfs.usage(&root, scan)).await
    }
}
