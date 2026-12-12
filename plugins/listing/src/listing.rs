//! One open listing: its published snapshot, its writer state and its loader.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use arc_swap::ArcSwap;
use atomo_kernel::{EventSink, KernelError, KernelResult};
use atomo_protocol::{ListingEvent, ListingSpec};
use atomo_vfs::{BatchReceiver, Entry, Url, Vfs, WatchToken};
use parking_lot::Mutex;
use rayon::prelude::*;
use tokio_util::sync::CancellationToken;

use crate::chunk::{entry_id, ids_from, split, Chunk, Snapshot};
use crate::collation::Collation;
use crate::order::{merge, SortContext};
use crate::{INLINE_ROWS_MAX, RESET_INTERVAL};

/// Writer-side state; guarded by `Listing::writer`.
pub(crate) struct Writer {
    pub(crate) chunks: Vec<Arc<Chunk>>,
    pub(crate) spec: ListingSpec,
    pub(crate) order: Arc<Vec<u32>>,
    generation: u32,
    /// Live entries (excluding tombstones).
    pub(crate) loaded: u32,
    /// Tombstoned ids: removed by a change, still present in their chunk.
    pub(crate) dead: HashSet<u32>,
}

pub(crate) struct Listing {
    /// Canonical URI of the listed directory.
    pub(crate) dir: Url,
    /// Its [`Vfs::key`]: changes carrying this key are ours.
    pub(crate) key: Arc<str>,
    pub(crate) vfs: Arc<Vfs>,
    /// Released on `close`.
    pub(crate) watch: Mutex<Option<WatchToken>>,
    pub(crate) collation: Arc<Collation>,
    pub(crate) snapshot: ArcSwap<Snapshot>,
    pub(crate) writer: Mutex<Writer>,
    sink: EventSink,
    pub(crate) cancel: CancellationToken,
    opened: Instant,
}

/// What [`Listing::new`] needs besides the spec.
pub(crate) struct ListingSource {
    pub(crate) dir: Url,
    pub(crate) key: Arc<str>,
    pub(crate) vfs: Arc<Vfs>,
    pub(crate) watch: Option<WatchToken>,
    pub(crate) collation: Arc<Collation>,
    pub(crate) sink: EventSink,
    pub(crate) cancel: CancellationToken,
}

impl Listing {
    pub(crate) fn new(source: ListingSource, spec: ListingSpec) -> Listing {
        Listing {
            dir: source.dir,
            key: source.key,
            vfs: source.vfs,
            watch: Mutex::new(source.watch),
            collation: source.collation,
            snapshot: ArcSwap::from_pointee(Snapshot {
                generation: 0,
                chunks: Vec::new(),
                order: Default::default(),
                loaded: 0,
            }),
            writer: Mutex::new(Writer {
                chunks: Vec::new(),
                spec,
                order: Default::default(),
                generation: 0,
                loaded: 0,
                dead: HashSet::new(),
            }),
            sink: source.sink,
            cancel: source.cancel,
            opened: Instant::now(),
        }
    }

    pub(crate) fn emit(&self, event: ListingEvent) {
        (self.sink)(serde_json::to_value(event).expect("listing events serialize"));
    }

    fn elapsed_ms(&self) -> f64 {
        self.opened.elapsed().as_secs_f64() * 1000.0
    }

    /// Merge newly arrived chunks into the view and publish. Runs on a blocking thread.
    fn integrate(&self, new_chunks: Vec<Arc<Chunk>>) {
        let t0 = Instant::now();
        let mut guard = self.writer.lock();
        let w = &mut *guard;
        let first_new = w.chunks.len();
        w.chunks.extend(new_chunks);
        let ctx = SortContext {
            chunks: &w.chunks,
            spec: &w.spec,
            collation: &self.collation,
        };

        w.loaded += w.chunks[first_new..]
            .iter()
            .map(|c| c.entries.len() as u32)
            .sum::<u32>();
        let mut fresh: Vec<u32> = ids_from(&w.chunks, first_new)
            .filter(|&id| ctx.visible(id))
            .collect();
        fresh.par_sort_unstable_by(|&a, &b| ctx.compare(a, b));
        let order = if w.order.is_empty() {
            fresh
        } else {
            merge(&w.order, &fresh, |a, b| ctx.compare(a, b))
        };
        w.order = Arc::new(order);
        self.publish(w, t0);
    }

    /// Re-filter and re-sort everything under a new spec.
    pub(crate) fn set_spec(&self, spec: ListingSpec) {
        let t0 = Instant::now();
        let mut guard = self.writer.lock();
        let w = &mut *guard;
        w.spec = spec;
        let ctx = SortContext {
            chunks: &w.chunks,
            spec: &w.spec,
            collation: &self.collation,
        };
        let dead = &w.dead;
        let mut order: Vec<u32> = w
            .chunks
            .par_iter()
            .enumerate()
            .flat_map_iter(|(ci, chunk)| (0..chunk.entries.len()).map(move |o| entry_id(ci, o)))
            .filter(|&id| (dead.is_empty() || !dead.contains(&id)) && ctx.visible(id))
            .collect();
        order.par_sort_unstable_by(|&a, &b| ctx.compare(a, b));
        w.order = Arc::new(order);
        self.publish(w, t0);
    }

    pub(crate) fn publish(&self, w: &mut Writer, started: Instant) {
        w.generation += 1;
        let snapshot = Arc::new(Snapshot {
            generation: w.generation,
            chunks: w.chunks.clone(),
            order: w.order.clone(),
            loaded: w.loaded,
        });
        self.snapshot.store(snapshot.clone());
        let total = snapshot.order.len() as u32;
        let rows = (total <= INLINE_ROWS_MAX).then(|| {
            snapshot
                .order
                .iter()
                .map(|&id| snapshot.json_row(id))
                .collect()
        });
        self.emit(ListingEvent::Reset {
            generation: snapshot.generation,
            total,
            loaded: snapshot.loaded,
            rows,
            elapsed_ms: self.elapsed_ms(),
            sort_ms: started.elapsed().as_secs_f64() * 1000.0,
        });
    }

    fn complete(&self) {
        let s = self.snapshot.load();
        self.emit(ListingEvent::Complete {
            generation: s.generation,
            total: s.order.len() as u32,
            loaded: s.loaded,
            elapsed_ms: self.elapsed_ms(),
        });
    }
}

/// Run CPU-bound listing work off the async runtime.
pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> KernelResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| KernelError::internal(format!("listing worker failed: {e}")))
}

/// Drive one listing: receive batches, build chunks, integrate on a cadence.
pub(crate) async fn load(listing: Arc<Listing>, mut rx: BatchReceiver) {
    let mut pending: Vec<Entry> = Vec::new();
    let mut last_reset: Option<Instant> = None;
    let mut done = false;
    while !done {
        let msg = tokio::select! {
            msg = rx.recv() => msg,
            _ = listing.cancel.cancelled() => return,
        };
        // Coalesce whatever else is already queued.
        let mut msgs = vec![msg];
        while let Ok(more) = rx.try_recv() {
            msgs.push(Some(more));
        }
        for msg in msgs {
            match msg {
                Some(Ok(batch)) => {
                    pending.extend(batch.entries);
                    done |= batch.done;
                }
                Some(Err(e)) => {
                    listing.emit(ListingEvent::Error {
                        message: e.to_string(),
                    });
                    done = true;
                }
                // The provider hung up without `done`; treat what we have as complete.
                None => done = true,
            }
        }
        let due = last_reset.is_none_or(|t| t.elapsed() >= RESET_INTERVAL);
        if (due || done) && !pending.is_empty() {
            let entries = std::mem::take(&mut pending);
            let l = listing.clone();
            let ok = blocking(move || {
                let chunks: Vec<Arc<Chunk>> = split(entries)
                    .into_iter()
                    .map(|e| Arc::new(Chunk::build(e, &l.collation)))
                    .collect();
                l.integrate(chunks)
            })
            .await;
            if ok.is_err() {
                return;
            }
            last_reset = Some(Instant::now());
        }
    }
    if last_reset.is_none() {
        // Empty folder: still publish generation 1 so the UI can show "empty".
        let l = listing.clone();
        let _ = blocking(move || l.integrate(Vec::new())).await;
    }
    listing.complete();
}
