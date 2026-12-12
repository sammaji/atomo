//! The file-system provider adapter: a VFS [`Provider`] per scheme of a
//! `vfs-provider` component, so `gdrive://…` URIs list, read, preview,
//! thumbnail and copy like any other.
//!
//! The plugin gets **one instance**, created on first use and called one
//! call at a time (the guest may cache between calls). Every call runs with
//! the plugin's deadline and quotas on a blocking thread. A trap discards the
//! instance and counts toward the plugin's backoff; the next call starts a
//! fresh one, and listings and writers of the old instance fail
//! `unavailable` instead of reaching the new one.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use atomo_vfs::{
    BatchSender, BoxFuture, Capabilities, Entry, FileReader, FileWriter, Provider, VfsError,
    VfsResult, WriteMode, WriteOptions, BATCH_SIZE, FIRST_BATCH_SIZE, MAX_READ,
};
use parking_lot::{Mutex, RwLock};
use tokio_util::sync::CancellationToken;
use url::Url;
use wasmtime::component::ResourceAny;
use wasmtime::Store;

use crate::bindings::provider::exports::atomo::vfs::provider::{
    ProviderCaps, WriteMode as WitWriteMode,
};
use crate::bindings::provider::VfsProvider;
use crate::bindings::FsError;
use crate::container::{guest_error, MAX_PAGE};
use crate::convert::{from_wit_entry, fs_error};
use crate::runtime::{GuestError, PluginRuntime, Prepared};
use crate::store::StoreData;

/// The extension point a provider plugin names its schemes in.
pub const PROVIDERS_POINT: &str = "atomo.vfs/providers";

/// The capabilities a guest can report.
pub const PROVIDER_CAPS: Capabilities = Capabilities::WRITE
    .union(Capabilities::RENAME)
    .union(Capabilities::RANDOM_ACCESS)
    .union(Capabilities::CASE_INSENSITIVE);

fn from_caps(c: ProviderCaps) -> Capabilities {
    let mut out = Capabilities::NONE;
    for (flag, cap) in [
        (ProviderCaps::WRITE, Capabilities::WRITE),
        (ProviderCaps::RENAME, Capabilities::RENAME),
        (ProviderCaps::RANDOM_ACCESS, Capabilities::RANDOM_ACCESS),
        (
            ProviderCaps::CASE_INSENSITIVE,
            Capabilities::CASE_INSENSITIVE,
        ),
    ] {
        if c.contains(flag) {
            out |= cap;
        }
    }
    out
}

/// The live instance.
struct Live {
    store: Store<StoreData>,
    instance: VfsProvider,
    generation: u64,
}

/// A guest resource (listing cursor, writer) of one instance generation.
#[derive(Clone, Copy)]
struct Handle {
    resource: ResourceAny,
    generation: u64,
}

/// The plugin's instance and what outlives it.
pub struct Session {
    runtime: Arc<PluginRuntime>,
    live: Arc<tokio::sync::Mutex<Option<Live>>>,
    /// What the guest reported (or, before its first instance, the manifest).
    caps: RwLock<Capabilities>,
    generations: AtomicU64,
    /// Resources dropped host-side, released at the next call.
    graveyard: Mutex<Vec<Handle>>,
}

impl Session {
    /// `declared`: the contribution's capabilities, used until the guest
    /// reports its own.
    pub fn new(runtime: Arc<PluginRuntime>, declared: Capabilities) -> Arc<Session> {
        Arc::new(Session {
            runtime,
            live: Default::default(),
            caps: RwLock::new(declared.without(declared.without(PROVIDER_CAPS))),
            generations: Default::default(),
            graveyard: Mutex::new(Vec::new()),
        })
    }

    fn caps(&self) -> Capabilities {
        *self.caps.read()
    }

    fn writable(&self) -> bool {
        self.caps().contains(Capabilities::WRITE)
    }

    /// Run `f` against the instance (created first if needed) on a blocking
    /// thread, serialized with every other call of the plugin. `key` names
    /// the input for the poison-pill policy.
    async fn run<R: Send + 'static>(
        self: &Arc<Self>,
        key: Option<String>,
        f: impl FnOnce(&VfsProvider, &mut Store<StoreData>, u64) -> wasmtime::Result<R> + Send + 'static,
    ) -> VfsResult<R> {
        let rt = &self.runtime;
        rt.admit(key.as_deref()).map_err(guest_error)?;
        let prepared = rt.prepared().await.map_err(guest_error)?;
        let mut live = self.live.clone().lock_owned().await;
        let this = self.clone();
        let result = tokio::task::spawn_blocking(move || {
            if live.is_none() {
                *live = Some(this.start(&prepared)?);
            }
            let Live {
                store,
                instance,
                generation,
            } = live.as_mut().expect("started");
            let generation = *generation;
            let dead: Vec<Handle> = std::mem::take(&mut *this.graveyard.lock());
            for h in dead.into_iter().filter(|h| h.generation == generation) {
                let _ = h.resource.resource_drop(&mut *store);
            }
            let result = this
                .runtime
                .execute(store, |store| f(instance, store, generation));
            if result.as_ref().is_err_and(GuestError::is_trap) {
                *live = None;
            }
            result
        })
        .await
        .unwrap_or_else(|e| {
            Err(GuestError::Trap {
                plugin: rt.id.to_string(),
                message: format!("host task failed: {e}"),
            })
        });
        rt.record(key.as_deref(), result.as_ref().map(|_| ()));
        result.map_err(guest_error)
    }

    /// A fresh instance; asks it for its capabilities.
    fn start(&self, prepared: &Prepared) -> Result<Live, GuestError> {
        let Prepared::Provider(pre) = prepared else {
            unreachable!("world checked at activation")
        };
        let mut store = self.runtime.new_store();
        let (instance, caps) = self.runtime.execute(&mut store, |store| {
            let instance = pre.instantiate(&mut *store)?;
            let caps = instance
                .atomo_vfs_provider()
                .call_capabilities(&mut *store)?;
            Ok((instance, caps))
        })?;
        *self.caps.write() = from_caps(caps);
        let generation = self.generations.fetch_add(1, Ordering::Relaxed);
        Ok(Live {
            store,
            instance,
            generation,
        })
    }

    fn bury(&self, handle: Handle) {
        self.graveyard.lock().push(handle);
    }
}

/// The guest resource, if it belongs to the instance `generation` (else
/// the instance it lived in is gone).
fn current(handle: Handle, generation: u64, what: &str) -> Result<ResourceAny, FsError> {
    if handle.generation == generation {
        Ok(handle.resource)
    } else {
        Err(FsError::Unavailable(format!(
            "the {what} ended: the provider was restarted"
        )))
    }
}

/// Scheme names live as long as the process (`Provider::scheme` is
/// `&'static str`); intern them so re-registering doesn't leak.
fn intern(scheme: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let mut names = NAMES.get_or_init(Default::default).lock();
    names
        .entry(scheme.to_owned())
        .or_insert_with(|| Box::leak(scheme.to_owned().into_boxed_str()))
}

/// The [`Provider`] of one scheme over a [`Session`].
pub struct WasmProvider {
    scheme: &'static str,
    session: Arc<Session>,
}

impl WasmProvider {
    pub fn new(scheme: &str, session: Arc<Session>) -> WasmProvider {
        WasmProvider {
            scheme: intern(scheme),
            session,
        }
    }

    /// A call whose result is an entry.
    async fn entry_call(
        &self,
        uri: &Url,
        f: impl FnOnce(
                &VfsProvider,
                &mut Store<StoreData>,
            )
                -> wasmtime::Result<Result<crate::bindings::WitEntry, crate::bindings::FsError>>
            + Send
            + 'static,
    ) -> VfsResult<Entry> {
        let entry = self
            .session
            .run(Some(uri.to_string()), move |i, s, _| f(i, s))
            .await?
            .map_err(|e| fs_error(e, uri.as_str()))?;
        Ok(from_wit_entry(entry, self.session.writable()))
    }
}

impl Provider for WasmProvider {
    fn scheme(&self) -> &'static str {
        self.scheme
    }

    fn capabilities(&self) -> Capabilities {
        self.session.caps()
    }

    fn list(&self, dir: &Url, tx: BatchSender, cancel: CancellationToken) {
        let session = self.session.clone();
        let dir = dir.clone();
        self.session.runtime.handle().spawn(async move {
            let result = list(&session, &dir, &tx, &cancel).await;
            if let Err(e) = result {
                let _ = tx.send(Err(e)).await;
            }
        });
    }

    fn stat<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Entry>> {
        let target = uri.to_string();
        Box::pin(self.entry_call(uri, move |i, s| {
            i.atomo_vfs_provider().call_stat(s, &target)
        }))
    }

    fn open_reader<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Box<dyn FileReader>>> {
        Box::pin(async move {
            let entry = self.stat(uri).await?;
            if entry.is_dir() {
                return Err(VfsError::IsADirectory(uri.to_string()));
            }
            Ok(Box::new(WasmReader {
                session: self.session.clone(),
                uri: uri.clone(),
                entry,
            }) as Box<dyn FileReader>)
        })
    }

    fn open_writer<'a>(
        &'a self,
        uri: &'a Url,
        options: WriteOptions,
    ) -> BoxFuture<'a, VfsResult<Box<dyn FileWriter>>> {
        Box::pin(async move {
            let target = uri.to_string();
            let mode = match options.mode {
                WriteMode::CreateNew => WitWriteMode::CreateNew,
                WriteMode::Overwrite => WitWriteMode::Overwrite,
            };
            let (resource, generation) = self
                .session
                .run(Some(target.clone()), move |i, s, generation| {
                    let r = i.atomo_vfs_provider().call_write(s, &target, mode)?;
                    Ok(r.map(|r| (r, generation)))
                })
                .await?
                .map_err(|e| fs_error(e, uri.as_str()))?;
            Ok(Box::new(WasmWriter {
                session: self.session.clone(),
                uri: uri.clone(),
                handle: Some(Handle {
                    resource,
                    generation,
                }),
            }) as Box<dyn FileWriter>)
        })
    }

    fn create_dir<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Entry>> {
        let target = uri.to_string();
        Box::pin(self.entry_call(uri, move |i, s| {
            i.atomo_vfs_provider().call_create_dir(s, &target)
        }))
    }

    fn rename<'a>(
        &'a self,
        from: &'a Url,
        to: &'a Url,
        overwrite: bool,
    ) -> BoxFuture<'a, VfsResult<Entry>> {
        let (source, target) = (from.to_string(), to.to_string());
        Box::pin(self.entry_call(from, move |i, s| {
            i.atomo_vfs_provider()
                .call_rename(s, &source, &target, overwrite)
        }))
    }

    fn delete<'a>(
        &'a self,
        uri: &'a Url,
        recursive: bool,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, VfsResult<()>> {
        Box::pin(async move {
            let target = uri.to_string();
            self.session
                .run(Some(target.clone()), move |i, s, _| {
                    i.atomo_vfs_provider().call_delete(s, &target, recursive)
                })
                .await?
                .map_err(|e| fs_error(e, uri.as_str()))
        })
    }
}

/// Stream a listing: the guest's cursor, paged into batches.
async fn list(
    session: &Arc<Session>,
    dir: &Url,
    tx: &BatchSender,
    cancel: &CancellationToken,
) -> VfsResult<()> {
    let target = dir.to_string();
    let cursor = session
        .run(Some(target.clone()), move |i, s, generation| {
            let r = i.atomo_vfs_provider().call_list(s, &target)?;
            Ok(r.map(|resource| Handle {
                resource,
                generation,
            }))
        })
        .await?
        .map_err(|e| fs_error(e, dir.as_str()))?;
    let writable = session.writable();
    let max_entries = session.runtime.quotas.max_list_entries;
    let mut returned = 0usize;
    let mut first = true;
    let result = loop {
        if cancel.is_cancelled() || tx.is_closed() {
            break Ok(());
        }
        let max = if first { FIRST_BATCH_SIZE } else { BATCH_SIZE }.min(MAX_PAGE) as u32;
        first = false;
        let page = session
            .run(None, move |i, s, generation| {
                match current(cursor, generation, "listing") {
                    Ok(resource) => i.atomo_vfs_provider().entries().call_next(s, resource, max),
                    Err(e) => Ok(Err(e)),
                }
            })
            .await
            .and_then(|r| r.map_err(|e| fs_error(e, dir.as_str())));
        let page = match page {
            Ok(p) => p,
            Err(e) => break Err(e),
        };
        if page.len() > max as usize {
            break Err(VfsError::Io(format!(
                "plugin `{}` returned more entries than asked",
                session.runtime.id
            )));
        }
        returned += page.len();
        if returned > max_entries {
            break Err(VfsError::Io(format!(
                "{dir}: more than {max_entries} entries"
            )));
        }
        let done = page.is_empty();
        let entries = page
            .into_iter()
            .map(|e| from_wit_entry(e, writable))
            .collect();
        let batch = atomo_vfs::Batch { entries, done };
        if tx.send(Ok(batch)).await.is_err() || done {
            break Ok(());
        }
    };
    session.bury(cursor);
    result
}

struct WasmReader {
    session: Arc<Session>,
    uri: Url,
    entry: Entry,
}

impl FileReader for WasmReader {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn read_at(&mut self, offset: u64, len: usize) -> BoxFuture<'_, VfsResult<Vec<u8>>> {
        Box::pin(async move {
            let len =
                len.min(MAX_READ)
                    .min(self.session.runtime.quotas.max_read_len as usize) as u32;
            let target = self.uri.to_string();
            let bytes = self
                .session
                .run(Some(target.clone()), move |i, s, _| {
                    i.atomo_vfs_provider().call_read(s, &target, offset, len)
                })
                .await?
                .map_err(|e| fs_error(e, self.uri.as_str()))?;
            if bytes.len() > len as usize {
                return Err(VfsError::Io(format!(
                    "plugin `{}` returned more bytes than asked",
                    self.session.runtime.id
                )));
            }
            Ok(bytes)
        })
    }
}

struct WasmWriter {
    session: Arc<Session>,
    uri: Url,
    /// `None` once committed or aborted.
    handle: Option<Handle>,
}

impl WasmWriter {
    fn handle(&self) -> VfsResult<Handle> {
        self.handle
            .ok_or_else(|| VfsError::Io(format!("{}: the write already ended", self.uri)))
    }

    /// Commit or abort: the last call on the writer, which then drops it.
    async fn finish(
        session: Arc<Session>,
        uri: Url,
        handle: Handle,
        commit: bool,
    ) -> VfsResult<Option<Entry>> {
        let writable = session.writable();
        let result = session
            .run(Some(uri.to_string()), move |i, s, generation| {
                let resource = match current(handle, generation, "write") {
                    Ok(resource) => resource,
                    Err(e) => return Ok(Err(e)),
                };
                let writer = i.atomo_vfs_provider().writer();
                let result = if commit {
                    writer.call_commit(&mut *s, resource)?.map(Some)
                } else {
                    writer.call_abort(&mut *s, resource)?;
                    Ok(None)
                };
                resource.resource_drop(&mut *s)?;
                Ok(result)
            })
            .await?
            .map_err(|e| fs_error(e, uri.as_str()))?;
        Ok(result.map(|e| from_wit_entry(e, writable)))
    }
}

impl FileWriter for WasmWriter {
    fn write(&mut self, data: Vec<u8>) -> BoxFuture<'_, VfsResult<()>> {
        Box::pin(async move {
            let handle = self.handle()?;
            self.session
                .run(None, move |i, s, generation| {
                    match current(handle, generation, "write") {
                        Ok(resource) => i
                            .atomo_vfs_provider()
                            .writer()
                            .call_write(s, resource, &data),
                        Err(e) => Ok(Err(e)),
                    }
                })
                .await?
                .map_err(|e| fs_error(e, self.uri.as_str()))
        })
    }

    fn commit(mut self: Box<Self>) -> BoxFuture<'static, VfsResult<Entry>> {
        let (session, uri, handle) = (self.session.clone(), self.uri.clone(), self.handle.take());
        Box::pin(async move {
            let handle =
                handle.ok_or_else(|| VfsError::Io(format!("{uri}: the write already ended")))?;
            let entry = Self::finish(session, uri.clone(), handle, true).await?;
            entry.ok_or_else(|| VfsError::Io(format!("{uri}: no entry after commit")))
        })
    }

    fn abort(mut self: Box<Self>) -> BoxFuture<'static, VfsResult<()>> {
        let (session, uri, handle) = (self.session.clone(), self.uri.clone(), self.handle.take());
        Box::pin(async move {
            match handle {
                Some(handle) => Self::finish(session, uri, handle, false).await.map(|_| ()),
                None => Ok(()),
            }
        })
    }
}

impl Drop for WasmWriter {
    fn drop(&mut self) {
        // Dropping the guest's writer without a commit discards the write.
        if let Some(handle) = self.handle.take() {
            self.session.bury(handle);
        }
    }
}
