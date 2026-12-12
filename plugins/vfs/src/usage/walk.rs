//! The generic scan: any provider, walked through its listings, a few
//! directories at a time.

use std::sync::Arc;

use atomo_protocol::EntryKind;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use url::Url;

use super::{UsageScan, UsageTree};
use crate::provider::BoxFuture;
use crate::scoped::{confined, confinement};
use crate::{uri, Vfs, VfsResult};

/// Listings in flight at once (remote providers are latency-bound).
const CONCURRENT_LISTINGS: usize = 8;

pub(super) async fn walk(vfs: &Arc<Vfs>, root: &Url, scan: &UsageScan) -> VfsResult<UsageTree> {
    let entry = vfs.stat(root).await?;
    let name = uri::file_name(root).unwrap_or_default();
    scan.progress.add(1, entry.size);
    if !entry.is_navigable() {
        return Ok(UsageTree::leaf(name, entry.kind, entry.size));
    }
    let limit = Arc::new(Semaphore::new(CONCURRENT_LISTINGS));
    Ok(walk_dir(vfs.clone(), root.clone(), name, 0, scan.clone(), limit).await)
}

fn walk_dir(
    vfs: Arc<Vfs>,
    dir: Url,
    name: String,
    depth: usize,
    scan: UsageScan,
    limit: Arc<Semaphore>,
) -> BoxFuture<'static, UsageTree> {
    Box::pin(async move {
        let mut node = UsageTree::dir(name);
        if scan.cancel.is_cancelled() {
            return node;
        }
        let entries = {
            let _permit = limit.acquire().await;
            vfs.list_all(&dir).await
        };
        let entries = match entries {
            Ok(entries) => entries,
            Err(_) => {
                scan.progress.error();
                return node;
            }
        };
        let keep = depth < scan.depth;
        let per_entry = scan.filter.per_entry();
        // Spawned subtasks lose the task-local confinement: carry it over.
        let confinement = confinement();
        let mut subdirs = JoinSet::new();
        for e in entries {
            let Ok(child) = uri::join(&dir, &e.name) else {
                continue;
            };
            if e.kind == EntryKind::Directory {
                if !scan.filter.enter(&child) {
                    continue;
                }
                scan.progress.add(1, 0);
                let fut = walk_dir(
                    vfs.clone(),
                    child,
                    e.name.to_string(),
                    depth + 1,
                    scan.clone(),
                    limit.clone(),
                );
                match &confinement {
                    Some(c) => subdirs.spawn(confined(c.clone(), fut)),
                    None => subdirs.spawn(fut),
                };
            } else if !per_entry || scan.filter.admit(&child) {
                scan.progress.add(1, e.size);
                node.absorb(UsageTree::leaf(e.name.to_string(), e.kind, e.size), keep);
            }
        }
        while let Some(done) = subdirs.join_next().await {
            match done {
                Ok(child) => node.absorb(child, keep),
                Err(_) => scan.progress.error(),
            }
        }
        node
    })
}
