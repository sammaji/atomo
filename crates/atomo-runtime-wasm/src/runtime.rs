//! One loaded plugin: its prepared component, limits, concurrency slots and
//! health.
//!
//! - **Preparation** happens at activation: a cached artifact is loaded
//!   synchronously (milliseconds); a cache miss compiles on a background
//!   thread so startup never waits for Cranelift. Calls that arrive first
//!   wait for it. No guest code runs until a call.
//! - **Instances**: `InstancePre` makes instantiation cheap, so stateless
//!   worlds (thumbnailers) get a fresh instance per call from the
//!   pooling allocator (no state leaks between calls, a trap discards
//!   nothing else). `concurrency: "serial"` allows one call at a time,
//!   `"parallel"` up to [`Limits::concurrency`]. Containers keep one
//!   instance per open archive (the archive is guest state); a file-system
//!   provider keeps one instance for the plugin, called one call at a time.
//! - **Failures**: a trap, deadline or memory overrun becomes a
//!   [`GuestError`] naming the plugin; the instance is discarded. Repeated
//!   traps put the plugin into exponential backoff (the "restart"), and an
//!   input that trapped twice is refused without running (poison pill).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::sync::{watch, Semaphore};
use wasmtime::component::Component;
use wasmtime::Store;

use crate::bindings::container::ContainerProviderPre;
use crate::bindings::container01::ContainerProviderPre as ContainerProvider01Pre;
use crate::bindings::provider::VfsProviderPre;
use crate::bindings::thumbnailer::ThumbnailerPre;
use crate::check::World;
use crate::engine::WasmEngine;
use crate::health::{Health, Refusal};
use crate::limits::Limits;
use crate::linker::linker;
use crate::log::LogSink;
use crate::net::NetHost;
use crate::store::{self, Fault, Quotas, StoreData};

/// A failed guest call, attributed to its plugin.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GuestError {
    #[error("plugin `{plugin}` exceeded its {}-ms call deadline", timeout.as_millis())]
    Deadline { plugin: String, timeout: Duration },
    #[error("plugin `{plugin}` exceeded its memory limit of {mib} MiB")]
    Memory { plugin: String, mib: usize },
    #[error("plugin `{plugin}` trapped: {message}")]
    Trap { plugin: String, message: String },
    #[error("plugin `{plugin}` exceeded a host quota: {message}")]
    Quota { plugin: String, message: String },
    #[error("plugin `{plugin}` is backing off after repeated failures (retry in {}s)", retry.as_secs().max(1))]
    BackingOff { plugin: String, retry: Duration },
    #[error("plugin `{plugin}` failed on this input before; not retried")]
    Poisoned { plugin: String },
    #[error("plugin `{plugin}` is unavailable: {message}")]
    Unavailable { plugin: String, message: String },
}

impl GuestError {
    /// The instance died (trap, deadline, memory): counts toward backoff.
    pub fn is_trap(&self) -> bool {
        matches!(
            self,
            GuestError::Deadline { .. } | GuestError::Memory { .. } | GuestError::Trap { .. }
        )
    }
}

/// A component ready to instantiate, typed by world.
pub enum Prepared {
    Thumbnailer(ThumbnailerPre<StoreData>),
    Container01(ContainerProvider01Pre<StoreData>),
    Container(ContainerProviderPre<StoreData>),
    Provider(VfsProviderPre<StoreData>),
}

impl Prepared {
    pub fn new(
        engine: &WasmEngine,
        world: World,
        component: &Component,
    ) -> wasmtime::Result<Prepared> {
        let linker = linker(&engine.engine, world)?;
        let pre = linker.instantiate_pre(component)?;
        Ok(match world {
            World::Thumbnailer => Prepared::Thumbnailer(ThumbnailerPre::new(pre)?),
            World::ContainerProvider01 => Prepared::Container01(ContainerProvider01Pre::new(pre)?),
            World::ContainerProvider => Prepared::Container(ContainerProviderPre::new(pre)?),
            World::VfsProvider => Prepared::Provider(VfsProviderPre::new(pre)?),
        })
    }
}

/// Counters for diagnostics.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub calls: u64,
    pub traps: u64,
    /// Compilation time, when this activation compiled (cache miss).
    pub compiled: Option<Duration>,
    /// Activation → prepared (load or compile, link).
    pub prepare: Option<Duration>,
    pub cache_hit: bool,
}

type ReadyState = Option<Result<Arc<Prepared>, String>>;

pub struct PluginRuntime {
    pub id: Arc<str>,
    pub world: World,
    pub sha: [u8; 32],
    pub limits: Limits,
    pub quotas: Quotas,
    engine: Arc<WasmEngine>,
    log: LogSink,
    rt: tokio::runtime::Handle,
    ready: watch::Receiver<ReadyState>,
    slots: Semaphore,
    health: Mutex<Health>,
    stats: Mutex<Stats>,
    /// Settings, HTTP and tokens, set at activation for networked worlds.
    net: OnceLock<Arc<NetHost>>,
}

/// What preparing needs (moved to a background thread on a cache miss).
pub struct Source {
    pub bytes: Arc<[u8]>,
    pub cache_dir: Option<std::path::PathBuf>,
}

impl PluginRuntime {
    /// Load the cached artifact now, or start compiling in the background.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        id: &str,
        world: World,
        sha: [u8; 32],
        source: Source,
        limits: Limits,
        quotas: Quotas,
        engine: Arc<WasmEngine>,
        memo: Arc<Mutex<HashMap<[u8; 32], Component>>>,
        log: LogSink,
        rt: tokio::runtime::Handle,
    ) -> Arc<PluginRuntime> {
        let (tx, rx) = watch::channel(None);
        let this = Arc::new(PluginRuntime {
            id: id.into(),
            world,
            sha,
            slots: Semaphore::new(limits.concurrency),
            limits,
            quotas,
            engine: engine.clone(),
            log,
            rt,
            ready: rx,
            health: Mutex::new(Health::default()),
            stats: Mutex::new(Stats::default()),
            net: OnceLock::new(),
        });
        let started = Instant::now();
        let finish = {
            let this = this.clone();
            move |component: Result<(Component, Option<Duration>, bool), String>| {
                let prepared = component.and_then(|(c, compiled, hit)| {
                    let mut s = this.stats.lock();
                    s.compiled = compiled;
                    s.cache_hit = hit;
                    Prepared::new(&this.engine, world, &c)
                        .map(Arc::new)
                        .map_err(|e| format!("cannot link `{}`: {e:#}", world.name()))
                });
                this.stats.lock().prepare = Some(started.elapsed());
                let _ = tx.send(Some(prepared));
            }
        };
        let cached = memo
            .lock()
            .get(&sha)
            .cloned()
            .map(|c| (c, true))
            .or_else(|| {
                engine
                    .load_cached(source.cache_dir.as_deref(), &sha)
                    .map(|c| (c, true))
            });
        if let Some((c, hit)) = cached {
            memo.lock().insert(sha, c.clone());
            finish(Ok((c, None, hit)));
        } else {
            let id = id.to_owned();
            let spawn = std::thread::Builder::new()
                .name(format!("atomo-wasm-compile-{id}"))
                .spawn(move || {
                    let result = engine
                        .compile_to_cache(source.cache_dir.as_deref(), &sha, &source.bytes)
                        .map(|(c, took)| {
                            memo.lock().insert(sha, c.clone());
                            (c, Some(took), false)
                        })
                        .map_err(|e| format!("cannot compile: {e:#}"));
                    finish(result);
                });
            if let Err(e) = spawn {
                eprintln!("[atomo] {id}: cannot start the compiler thread: {e}");
            }
        }
        this
    }

    /// The async runtime guest calls are scheduled from.
    pub fn handle(&self) -> &tokio::runtime::Handle {
        &self.rt
    }

    pub fn stats(&self) -> Stats {
        self.stats.lock().clone()
    }

    /// Wait until the component is compiled and linked.
    pub async fn prepared(&self) -> Result<Arc<Prepared>, GuestError> {
        let mut rx = self.ready.clone();
        let state = rx
            .wait_for(|s| s.is_some())
            .await
            .map_err(|_| self.unavailable("preparation was abandoned"))?;
        match state.as_ref().expect("checked") {
            Ok(p) => Ok(p.clone()),
            Err(e) => Err(self.unavailable(e)),
        }
    }

    fn unavailable(&self, message: impl Into<String>) -> GuestError {
        GuestError::Unavailable {
            plugin: self.id.to_string(),
            message: message.into(),
        }
    }

    /// Give a networked world its settings, HTTP and tokens (once).
    pub fn connect(&self, net: Arc<NetHost>) {
        let _ = self.net.set(net);
    }

    /// A store with this plugin's limits, quotas and log.
    pub fn new_store(&self) -> Store<StoreData> {
        let mut data = StoreData::new(
            self.id.clone(),
            self.limits.memory,
            self.quotas.clone(),
            self.log.clone(),
            self.rt.clone(),
        );
        data.net = self.net.get().cloned();
        store::new_store(&self.engine.engine, data)
    }

    /// Refuse early: backing off, or a poisoned input.
    pub fn admit(&self, key: Option<&str>) -> Result<(), GuestError> {
        let plugin = self.id.to_string();
        match self.health.lock().refusal(key, Instant::now()) {
            None => Ok(()),
            Some(Refusal::BackingOff { retry }) => Err(GuestError::BackingOff { plugin, retry }),
            Some(Refusal::Poisoned) => Err(GuestError::Poisoned { plugin }),
        }
    }

    /// Account for a call's outcome.
    pub fn record(&self, key: Option<&str>, result: Result<(), &GuestError>) {
        self.stats.lock().calls += 1;
        let now = Instant::now();
        match result {
            Err(e) if e.is_trap() => {
                self.stats.lock().traps += 1;
                if let Some(backoff) = self.health.lock().trapped(key, now) {
                    (self.log)(
                        &self.id,
                        crate::bindings::Level::Warn,
                        &format!(
                            "repeated failures; backing off for {}s ({e})",
                            backoff.as_secs()
                        ),
                    );
                }
            }
            _ => self.health.lock().succeeded(now),
        }
    }

    /// Run `f` against `store` with the per-call deadline armed, and turn
    /// failures into attributed [`GuestError`]s. Runs on the calling
    /// (blocking) thread.
    pub fn execute<R>(
        &self,
        store: &mut Store<StoreData>,
        f: impl FnOnce(&mut Store<StoreData>) -> wasmtime::Result<R>,
    ) -> Result<R, GuestError> {
        store::begin_call(store, self.limits.timeout);
        let result = f(store);
        let data = store.data();
        match result {
            Ok(r) => match &data.quota_fault {
                Some(q) => Err(GuestError::Quota {
                    plugin: self.id.to_string(),
                    message: q.clone(),
                }),
                None => Ok(r),
            },
            Err(e) => Err(match &data.limiter.fault {
                Some(Fault::Deadline(t)) => GuestError::Deadline {
                    plugin: self.id.to_string(),
                    timeout: *t,
                },
                Some(Fault::Memory { cap }) => GuestError::Memory {
                    plugin: self.id.to_string(),
                    mib: cap >> 20,
                },
                Some(Fault::Quota(q)) => GuestError::Quota {
                    plugin: self.id.to_string(),
                    message: q.clone(),
                },
                None => {
                    let stderr = data.stderr_text();
                    let mut message = format!("{e:#}");
                    message.truncate(800);
                    if !stderr.is_empty() {
                        message = format!("{stderr} ({message})");
                    }
                    GuestError::Trap {
                        plugin: self.id.to_string(),
                        message,
                    }
                }
            }),
        }
    }

    /// One stateless call: admit, wait for preparation and a slot, then run
    /// `f` with a fresh store on a blocking thread.
    pub async fn call<R: Send + 'static>(
        self: &Arc<Self>,
        key: Option<String>,
        f: impl FnOnce(&PluginRuntime, &mut Store<StoreData>, &Prepared) -> Result<R, GuestError>
            + Send
            + 'static,
    ) -> Result<R, GuestError> {
        self.admit(key.as_deref())?;
        let prepared = self.prepared().await?;
        let _permit = self
            .slots
            .acquire()
            .await
            .map_err(|_| self.unavailable("shutting down"))?;
        let this = self.clone();
        let result = tokio::task::spawn_blocking(move || {
            let mut store = this.new_store();
            f(&this, &mut store, &prepared)
        })
        .await
        .unwrap_or_else(|e| {
            Err(GuestError::Trap {
                plugin: self.id.to_string(),
                message: format!("host task failed: {e}"),
            })
        });
        self.record(key.as_deref(), result.as_ref().map(|_| ()));
        result
    }

    /// Acquire a concurrency slot (stateful sessions use this directly).
    pub async fn slot(&self) -> Result<tokio::sync::SemaphorePermit<'_>, GuestError> {
        self.slots
            .acquire()
            .await
            .map_err(|_| self.unavailable("shutting down"))
    }
}
