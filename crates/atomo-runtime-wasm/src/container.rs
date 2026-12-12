//! The container adapter: a [`ContainerBackend`] over a
//! `container-provider` component (API 0.1 or 0.2: same shapes, different
//! bindings). Each open archive is a session: one instance (the archive is
//! guest state) holding the outer file's blob.
//! Calls into a session are serialized; a trap kills the session (the VFS
//! reopens on next use) and counts toward the plugin's backoff and the
//! archive's poison pill.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use atomo_vfs::container::{Archive, ContainerBackend, EntryCursor, OuterFile};
use atomo_vfs::{BoxFuture, Entry, VfsError, VfsResult};
use parking_lot::Mutex;
use wasmtime::component::ResourceAny;
use wasmtime::Store;

use crate::bindings::{container, container01, FsError, WitEntry};
use crate::convert::{from_wit, fs_error};
use crate::imports::BlobState;
use crate::runtime::{GuestError, PluginRuntime, Prepared};
use crate::store::StoreData;

/// Entries asked of the guest per `next`.
pub const MAX_PAGE: usize = 4096;

pub struct WasmContainer {
    runtime: Arc<PluginRuntime>,
}

impl WasmContainer {
    pub fn new(runtime: Arc<PluginRuntime>) -> WasmContainer {
        WasmContainer { runtime }
    }
}

pub fn guest_error(e: GuestError) -> VfsError {
    match e {
        GuestError::BackingOff { .. } | GuestError::Unavailable { .. } => {
            VfsError::Unavailable(e.to_string())
        }
        other => VfsError::Io(other.to_string()),
    }
}

/// An instantiated container component, of either API version.
enum Instance {
    V01(container01::ContainerProvider),
    V02(container::ContainerProvider),
}

/// Run the same call against whichever bindings the instance has: their
/// signatures are identical, their types are not.
macro_rules! on_instance {
    ($instance:expr, $i:ident => $call:expr) => {
        match $instance {
            Instance::V01($i) => $call,
            Instance::V02($i) => $call,
        }
    };
}

impl Instance {
    fn new(prepared: &Prepared, store: &mut Store<StoreData>) -> wasmtime::Result<Instance> {
        Ok(match prepared {
            Prepared::Container01(pre) => Instance::V01(pre.instantiate(store)?),
            Prepared::Container(pre) => Instance::V02(pre.instantiate(store)?),
            _ => unreachable!("world checked at activation"),
        })
    }

    fn open(
        &self,
        store: &mut Store<StoreData>,
        blob: wasmtime::component::Resource<BlobState>,
    ) -> wasmtime::Result<Result<ResourceAny, FsError>> {
        on_instance!(self, i => i.atomo_vfs_container().call_open(store, blob))
    }

    fn list(
        &self,
        store: &mut Store<StoreData>,
        archive: ResourceAny,
        dir: &str,
    ) -> wasmtime::Result<Result<ResourceAny, FsError>> {
        on_instance!(self, i => i.atomo_vfs_container().archive().call_list(store, archive, dir))
    }

    fn stat(
        &self,
        store: &mut Store<StoreData>,
        archive: ResourceAny,
        path: &str,
    ) -> wasmtime::Result<Result<WitEntry, FsError>> {
        on_instance!(self, i => i.atomo_vfs_container().archive().call_stat(store, archive, path))
    }

    fn read(
        &self,
        store: &mut Store<StoreData>,
        archive: ResourceAny,
        path: &str,
        offset: u64,
        len: u32,
    ) -> wasmtime::Result<Result<Vec<u8>, FsError>> {
        on_instance!(self, i => i
            .atomo_vfs_container()
            .archive()
            .call_read(store, archive, path, offset, len))
    }

    fn next(
        &self,
        store: &mut Store<StoreData>,
        cursor: ResourceAny,
        max: u32,
    ) -> wasmtime::Result<Result<Vec<WitEntry>, FsError>> {
        on_instance!(self, i => i.atomo_vfs_container().entries().call_next(store, cursor, max))
    }
}

struct Session {
    runtime: Arc<PluginRuntime>,
    key: String,
    uri: String,
    store: Mutex<Store<StoreData>>,
    instance: Instance,
    archive: ResourceAny,
    alive: AtomicBool,
    /// Guest resources to drop at the next call (drops never block).
    graveyard: Mutex<Vec<ResourceAny>>,
}

impl Session {
    /// Run `f` in this session on a blocking thread.
    async fn run<R: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&Session, &mut Store<StoreData>) -> wasmtime::Result<R> + Send + 'static,
    ) -> VfsResult<R> {
        if !self.alive.load(Ordering::Relaxed) {
            return Err(VfsError::Unavailable(format!(
                "{}: the archive session ended",
                self.uri
            )));
        }
        self.runtime.admit(Some(&self.key)).map_err(guest_error)?;
        let this = self.clone();
        let result = tokio::task::spawn_blocking(move || {
            let mut store = this.store.lock();
            for r in this.graveyard.lock().drain(..) {
                let _ = r.resource_drop(&mut *store);
            }
            let r = this.runtime.execute(&mut store, |s| f(&this, s));
            if r.as_ref().is_err_and(|e| e.is_trap()) {
                this.alive.store(false, Ordering::Relaxed);
            }
            r
        })
        .await
        .unwrap_or_else(|e| {
            Err(GuestError::Trap {
                plugin: self.runtime.id.to_string(),
                message: format!("host task failed: {e}"),
            })
        });
        self.runtime
            .record(Some(&self.key), result.as_ref().map(|_| ()));
        result.map_err(guest_error)
    }
}

/// Entries cached per open archive: a container's directories don't change
/// while its outer file keeps its version, so a re-list (the listing engine
/// reopening a folder) costs no guest calls.
pub const MAX_CACHED_ENTRIES: usize = 1 << 20;

struct WasmArchive {
    session: Arc<Session>,
    listings: Arc<Mutex<Listings>>,
}

#[derive(Default)]
struct Listings {
    dirs: std::collections::HashMap<String, Arc<Vec<Entry>>>,
    entries: usize,
}

impl ContainerBackend for WasmContainer {
    fn open(&self, outer: OuterFile) -> BoxFuture<'_, VfsResult<Arc<dyn Archive>>> {
        Box::pin(async move {
            let rt = &self.runtime;
            let key = format!("{}#{:x}", outer.uri, outer.entry.version);
            rt.admit(Some(&key)).map_err(guest_error)?;
            let prepared = rt.prepared().await.map_err(guest_error)?;
            let runtime = rt.clone();
            let uri = outer.uri.to_string();
            let size = outer.entry.size;
            let k = key.clone();
            let opened = tokio::task::spawn_blocking(move || {
                let mut store = runtime.new_store();
                let blob = BlobState::new(outer.reader, Some(size), None);
                let result = runtime.execute(&mut store, |store| {
                    let instance = Instance::new(&prepared, store)?;
                    let blob = store.data_mut().push_blob(blob)?;
                    let archive = instance.open(store, blob)?;
                    Ok((instance, archive))
                });
                match result {
                    Ok((instance, Ok(archive))) => Ok(Ok(Session {
                        runtime: runtime.clone(),
                        key: k,
                        uri,
                        store: Mutex::new(store),
                        instance,
                        archive,
                        alive: AtomicBool::new(true),
                        graveyard: Mutex::new(Vec::new()),
                    })),
                    Ok((_, Err(e))) => Ok(Err(e)),
                    Err(e) => Err(e),
                }
            })
            .await
            .unwrap_or_else(|e| {
                Err(GuestError::Trap {
                    plugin: rt.id.to_string(),
                    message: format!("host task failed: {e}"),
                })
            });
            rt.record(Some(&key), opened.as_ref().map(|_| ()));
            match opened {
                Ok(Ok(session)) => Ok(Arc::new(WasmArchive {
                    session: Arc::new(session),
                    listings: Default::default(),
                }) as Arc<dyn Archive>),
                Ok(Err(e)) => Err(fs_error(
                    e,
                    &format!("{} (opened by {})", key_uri(&key), rt.id),
                )),
                Err(e) => Err(guest_error(e)),
            }
        })
    }
}

fn key_uri(key: &str) -> &str {
    key.rsplit_once('#').map_or(key, |(u, _)| u)
}

impl Archive for WasmArchive {
    fn list<'a>(&'a self, inner_dir: &'a str) -> BoxFuture<'a, VfsResult<Box<dyn EntryCursor>>> {
        Box::pin(async move {
            if let Some(cached) = self.listings.lock().dirs.get(inner_dir).cloned() {
                return Ok(Box::new(CachedCursor(cached, 0)) as Box<dyn EntryCursor>);
            }
            let inner = inner_dir.to_owned();
            let session = self.session.clone();
            let cursor = self
                .session
                .run(move |s, store| s.instance.list(store, s.archive, &inner))
                .await?
                .map_err(|e| fs_error(e, &format!("{}!{inner_dir}", session.uri)))?;
            Ok(Box::new(WasmCursor {
                session,
                cursor: Some(cursor),
                returned: 0,
                collected: Some((inner_dir.to_owned(), Vec::new(), self.listings.clone())),
            }) as Box<dyn EntryCursor>)
        })
    }

    fn stat<'a>(&'a self, inner_path: &'a str) -> BoxFuture<'a, VfsResult<Entry>> {
        Box::pin(async move {
            let inner = inner_path.to_owned();
            let e = self
                .session
                .run(move |s, store| s.instance.stat(store, s.archive, &inner))
                .await?
                .map_err(|e| fs_error(e, &format!("{}!{inner_path}", self.session.uri)))?;
            Ok(from_wit(e))
        })
    }

    fn read<'a>(
        &'a self,
        inner_path: &'a str,
        offset: u64,
        len: usize,
    ) -> BoxFuture<'a, VfsResult<Vec<u8>>> {
        Box::pin(async move {
            let inner = inner_path.to_owned();
            let len = len.min(self.session.runtime.quotas.max_read_len as usize) as u32;
            let bytes = self
                .session
                .run(move |s, store| s.instance.read(store, s.archive, &inner, offset, len))
                .await?
                .map_err(|e| fs_error(e, &format!("{}!{inner_path}", self.session.uri)))?;
            if bytes.len() > len as usize {
                return Err(VfsError::Io(format!(
                    "plugin `{}` returned more bytes than asked",
                    self.session.runtime.id
                )));
            }
            Ok(bytes)
        })
    }

    fn is_alive(&self) -> bool {
        self.session.alive.load(Ordering::Relaxed)
    }
}

struct WasmCursor {
    session: Arc<Session>,
    cursor: Option<ResourceAny>,
    returned: usize,
    /// The listing so far, cached when it completes.
    collected: Option<(String, Vec<Entry>, Arc<Mutex<Listings>>)>,
}

struct CachedCursor(Arc<Vec<Entry>>, usize);

impl EntryCursor for CachedCursor {
    fn next(&mut self, max: usize) -> BoxFuture<'_, VfsResult<Vec<Entry>>> {
        let end = (self.1 + max.max(1)).min(self.0.len());
        let page = self.0[self.1..end].to_vec();
        self.1 = end;
        Box::pin(std::future::ready(Ok(page)))
    }
}

impl EntryCursor for WasmCursor {
    fn next(&mut self, max: usize) -> BoxFuture<'_, VfsResult<Vec<Entry>>> {
        Box::pin(async move {
            let Some(cursor) = self.cursor else {
                return Ok(Vec::new());
            };
            let max = max.clamp(1, MAX_PAGE) as u32;
            let page = self
                .session
                .run(move |s, store| s.instance.next(store, cursor, max))
                .await?
                .map_err(|e| fs_error(e, &self.session.uri))?;
            if page.len() > max as usize {
                return Err(VfsError::Io(format!(
                    "plugin `{}` returned more entries than asked",
                    self.session.runtime.id
                )));
            }
            self.returned += page.len();
            if self.returned > self.session.runtime.quotas.max_list_entries {
                return Err(VfsError::Io(format!(
                    "{}: more than {} entries",
                    self.session.uri, self.session.runtime.quotas.max_list_entries
                )));
            }
            if page.is_empty() {
                if let Some(c) = self.cursor.take() {
                    self.session.graveyard.lock().push(c);
                }
                if let Some((dir, all, cache)) = self.collected.take() {
                    let mut cache = cache.lock();
                    if cache.entries + all.len() <= MAX_CACHED_ENTRIES {
                        cache.entries += all.len();
                        cache.dirs.insert(dir, Arc::new(all));
                    }
                }
                return Ok(Vec::new());
            }
            let page: Vec<Entry> = page.into_iter().map(from_wit).collect();
            if let Some((_, all, _)) = &mut self.collected {
                if all.len() + page.len() <= MAX_CACHED_ENTRIES {
                    all.extend(page.iter().cloned());
                } else {
                    self.collected = None;
                }
            }
            Ok(page)
        })
    }
}

impl Drop for WasmCursor {
    fn drop(&mut self) {
        if let Some(c) = self.cursor.take() {
            self.session.graveyard.lock().push(c);
        }
    }
}
