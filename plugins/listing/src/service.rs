//! The `atomo.listing` service: the registry of open listings.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use atomo_kernel::{EventSink, KernelError, KernelResult};
use atomo_protocol::rows::{self, RowRef};
use atomo_protocol::{
    CloseParams, EntryAtParams, EntryAtResult, FindParams, FindResult, IndexOfParams,
    IndexOfResult, OpenParams, OpenResult, SetSpecParams,
};
use atomo_vfs::{uri, Vfs};
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use crate::collation::Collation;
use crate::listing::{blocking, load, Listing, ListingSource};
use crate::order::starts_with_ci;
use crate::{live, MAX_WINDOW};

/// The `atomo.listing` service.
pub struct Listings {
    vfs: Arc<Vfs>,
    collation: Arc<Collation>,
    runtime: tokio::runtime::Handle,
    next_id: AtomicU32,
    open: Mutex<HashMap<u32, Arc<Listing>>>,
}

impl Listings {
    pub fn new(vfs: Arc<Vfs>, collation: Collation, runtime: tokio::runtime::Handle) -> Self {
        Self {
            vfs,
            collation: Arc::new(collation),
            runtime,
            next_id: AtomicU32::new(1),
            open: Default::default(),
        }
    }

    pub fn collation(&self) -> &Collation {
        &self.collation
    }

    pub fn open(&self, params: OpenParams, sink: EventSink) -> KernelResult<OpenResult> {
        let cancel = CancellationToken::new();
        let dir = self.vfs.canonicalize(&params.uri)?;
        // Subscribe before listing so no change between the two is missed.
        let changes = self.vfs.changes();
        let rx = self.vfs.list(&dir, cancel.clone())?;
        // A directory that cannot be watched still lists (and still sees
        // changes made through the router).
        let watch = self.vfs.watch(&dir).ok();
        let key: Arc<str> = self.vfs.key(&dir)?.into();
        let listing_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let listing = Arc::new(Listing::new(
            ListingSource {
                dir,
                key,
                vfs: self.vfs.clone(),
                watch,
                collation: self.collation.clone(),
                sink,
                cancel,
            },
            params.spec,
        ));
        self.open.lock().insert(listing_id, listing.clone());
        self.runtime.spawn(async move {
            load(listing.clone(), rx).await;
            live::follow(listing, changes).await;
        });
        Ok(OpenResult { listing_id })
    }

    pub async fn set_spec(&self, params: SetSpecParams) -> KernelResult<()> {
        let listing = self.get(params.listing_id)?;
        blocking(move || listing.set_spec(params.spec)).await
    }

    /// The window `[start, end)` of the current view, binary-encoded (see `atomo_protocol::rows`).
    pub fn rows(&self, listing_id: u32, start: u32, end: u32) -> KernelResult<Vec<u8>> {
        if end < start || end - start > MAX_WINDOW {
            return Err(KernelError::invalid_params(format!(
                "window [{start}, {end}) is invalid or larger than {MAX_WINDOW}"
            )));
        }
        let snapshot = self.get(listing_id)?.snapshot.load_full();
        let total = snapshot.order.len() as u32;
        let (start, end) = (start.min(total), end.min(total));
        let window: Vec<RowRef<'_>> = snapshot.order[start as usize..end as usize]
            .iter()
            .map(|&id| snapshot.row_ref(id))
            .collect();
        Ok(rows::encode(snapshot.generation, total, start, &window))
    }

    pub async fn find(&self, params: FindParams) -> KernelResult<FindResult> {
        let snapshot = self.get(params.listing_id)?.snapshot.load_full();
        blocking(move || {
            let order = &snapshot.order;
            let from = (params.from as usize).min(order.len());
            let index = (from..order.len())
                .chain(0..from)
                .find(|&i| starts_with_ci(&snapshot.entry(order[i]).name, &params.prefix))
                .map(|i| i as u32);
            FindResult { index }
        })
        .await
    }

    /// Where `name` is in the current view ("reveal after rename/create").
    pub async fn index_of(&self, params: IndexOfParams) -> KernelResult<IndexOfResult> {
        let snapshot = self.get(params.listing_id)?.snapshot.load_full();
        blocking(move || IndexOfResult {
            index: snapshot
                .order
                .iter()
                .position(|&id| *snapshot.entry(id).name == *params.name)
                .map(|i| i as u32),
            generation: snapshot.generation,
        })
        .await
    }

    /// The full entry at `index` of the current view.
    pub fn entry_at(&self, params: EntryAtParams) -> KernelResult<EntryAtResult> {
        let listing = self.get(params.listing_id)?;
        let snapshot = listing.snapshot.load_full();
        let &id = snapshot.order.get(params.index as usize).ok_or_else(|| {
            KernelError::invalid_params(format!("index {} is outside the view", params.index))
        })?;
        let e = snapshot.entry(id);
        let uri = uri::join(&listing.dir, &e.name)?;
        Ok(EntryAtResult {
            generation: snapshot.generation,
            id,
            entry: atomo_vfs::entry_json(&uri, e, None),
        })
    }

    pub fn close(&self, params: CloseParams) -> KernelResult<()> {
        if let Some(listing) = self.open.lock().remove(&params.listing_id) {
            listing.cancel.cancel();
            listing.watch.lock().take();
        }
        Ok(())
    }

    fn get(&self, id: u32) -> KernelResult<Arc<Listing>> {
        self.open
            .lock()
            .get(&id)
            .cloned()
            .ok_or_else(|| KernelError::not_found(format!("listing {id} is not open")))
    }
}
