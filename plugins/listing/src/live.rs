//! Live listings: follow the VFS change stream, re-stat what changed and
//! reconcile it into the view with stable ids.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use atomo_protocol::ListingEvent;
use atomo_vfs::{uri, Entry, VfsChange, VfsError};
use rayon::prelude::*;
use tokio::sync::broadcast::{self, error::RecvError};

use crate::chunk::{entry_id, ids_from, locate, split, Chunk};
use crate::listing::{blocking, Listing};
use crate::order::{merge, SortContext};

/// Changes are gathered this long after the first one before applying.
pub const LIVE_DEBOUNCE: Duration = Duration::from_millis(50);
/// More changed names than this in one window (an `npm install`) become one
/// full re-list instead of per-name re-stats.
pub const STORM_THRESHOLD: usize = 1_000;
/// During a storm, wait for a quiet [`LIVE_DEBOUNCE`]… but no longer than this.
pub const STORM_MAX_DELAY: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Pending {
    names: HashSet<Box<str>>,
    rescan: bool,
}

impl Pending {
    fn add(&mut self, change: VfsChange) {
        match change.name {
            _ if self.rescan => {}
            Some(name) => {
                self.names.insert(name);
                if self.names.len() > STORM_THRESHOLD {
                    self.rescan();
                }
            }
            None => self.rescan(),
        }
    }

    fn rescan(&mut self) {
        self.rescan = true;
        self.names = HashSet::new();
    }
}

/// Follow `changes` until the listing is cancelled.
pub(crate) async fn follow(listing: Arc<Listing>, mut changes: broadcast::Receiver<VfsChange>) {
    loop {
        let mut pending = Pending::default();
        // Wait for the first change to this directory.
        loop {
            let r = tokio::select! {
                r = changes.recv() => r,
                _ = listing.cancel.cancelled() => return,
            };
            match r {
                Ok(c) if *c.key == *listing.key => {
                    pending.add(c);
                    break;
                }
                Ok(_) => {}
                Err(RecvError::Lagged(_)) => {
                    pending.rescan();
                    break;
                }
                Err(RecvError::Closed) => return,
            }
        }
        // Debounce: gather more; during a storm, wait for quiet (bounded).
        let started = Instant::now();
        let mut deadline = tokio::time::Instant::now() + LIVE_DEBOUNCE;
        loop {
            let r = tokio::select! {
                r = changes.recv() => r,
                _ = tokio::time::sleep_until(deadline) => break,
                _ = listing.cancel.cancelled() => return,
            };
            match r {
                Ok(c) if *c.key == *listing.key => {
                    pending.add(c);
                    if pending.rescan && started.elapsed() < STORM_MAX_DELAY {
                        deadline = tokio::time::Instant::now() + LIVE_DEBOUNCE;
                    }
                }
                Ok(_) => {}
                Err(RecvError::Lagged(_)) => pending.rescan(),
                Err(RecvError::Closed) => return,
            }
        }
        if pending.rescan {
            relist(&listing).await;
        } else {
            restat(&listing, pending.names).await;
        }
    }
}

async fn restat(listing: &Arc<Listing>, names: HashSet<Box<str>>) {
    let mut updates = Vec::with_capacity(names.len());
    for name in names {
        let Ok(child) = uri::join(&listing.dir, &name) else {
            continue;
        };
        match listing.vfs.stat(&child).await {
            Ok(mut e) => {
                e.name = name.clone();
                updates.push((name, Some(e)));
            }
            Err(VfsError::NotFound(_) | VfsError::NotADirectory(_)) => updates.push((name, None)),
            // Transient or permission trouble: leave the row as it is.
            Err(_) => {}
        }
    }
    let l = listing.clone();
    let _ = blocking(move || l.reconcile(updates, false)).await;
}

async fn relist(listing: &Arc<Listing>) {
    match listing.vfs.list_all(&listing.dir).await {
        Ok(entries) => {
            let updates = entries
                .into_iter()
                .map(|e| (e.name.clone(), Some(e)))
                .collect();
            let l = listing.clone();
            let _ = blocking(move || l.reconcile(updates, true)).await;
        }
        Err(e) => listing.emit(ListingEvent::Error {
            message: e.to_string(),
        }),
    }
}

impl Listing {
    /// Reconcile `updates` (name → current entry, or `None` if gone) into the
    /// view. With `full`, `updates` is the whole directory: anything absent is
    /// removed. Unchanged rows keep their id; changed rows keep their id and
    /// are updated in place; new names get new ids. Publishes a new
    /// generation if anything changed.
    pub(crate) fn reconcile(&self, updates: Vec<(Box<str>, Option<Entry>)>, full: bool) {
        let t0 = Instant::now();
        let mut guard = self.writer.lock();
        let w = &mut *guard;

        // Current ids of the names involved (all live names on a full re-list).
        let wanted: HashSet<&str> = if full {
            HashSet::new()
        } else {
            updates.iter().map(|(n, _)| &**n).collect()
        };
        let mut current: HashMap<Box<str>, u32> = HashMap::new();
        for (ci, chunk) in w.chunks.iter().enumerate() {
            for (o, e) in chunk.entries.iter().enumerate() {
                let id = entry_id(ci, o);
                if (full || wanted.contains(&*e.name)) && !w.dead.contains(&id) {
                    current.insert(e.name.clone(), id);
                }
            }
        }

        let mut changed: Vec<(u32, Entry)> = Vec::new();
        let mut inserted: Vec<Entry> = Vec::new();
        let mut removed: Vec<u32> = Vec::new();
        for (name, entry) in updates {
            let id = current.remove(&name);
            match (id, entry) {
                (Some(id), Some(e)) => {
                    let (ci, o) = locate(id);
                    let old = &w.chunks[ci].entries[o];
                    if *old != e {
                        changed.push((id, e));
                    }
                }
                (Some(id), None) => removed.push(id),
                (None, Some(e)) => inserted.push(e),
                (None, None) => {}
            }
        }
        if full {
            removed.extend(current.into_values());
        }
        if changed.is_empty() && inserted.is_empty() && removed.is_empty() {
            return;
        }

        let affected: HashSet<u32> = changed
            .iter()
            .map(|(id, _)| *id)
            .chain(removed.iter().copied())
            .collect();
        for (id, e) in changed {
            let (ci, o) = locate(id);
            Arc::make_mut(&mut w.chunks[ci]).entries[o] = e;
        }
        w.loaded -= removed.len() as u32;
        w.dead.extend(removed);
        w.loaded += inserted.len() as u32;
        let first_new = w.chunks.len();
        if !inserted.is_empty() {
            w.chunks.extend(
                split(inserted)
                    .into_iter()
                    .map(|e| Arc::new(Chunk::build(e, &self.collation))),
            );
        }

        let ctx = SortContext {
            chunks: &w.chunks,
            spec: &w.spec,
            collation: &self.collation,
        };
        let kept: Vec<u32> = if affected.is_empty() {
            w.order.to_vec()
        } else {
            w.order
                .par_iter()
                .copied()
                .filter(|id| !affected.contains(id))
                .collect()
        };
        let mut fresh: Vec<u32> = affected
            .iter()
            .copied()
            .filter(|id| !w.dead.contains(id))
            .collect();
        fresh.extend(ids_from(&w.chunks, first_new));
        fresh.retain(|&id| ctx.visible(id));
        fresh.par_sort_unstable_by(|&a, &b| ctx.compare(a, b));
        w.order = Arc::new(merge(&kept, &fresh, |a, b| ctx.compare(a, b)));
        self.publish(w, t0);
    }
}
