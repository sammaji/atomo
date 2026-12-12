//! The Wasmtime engine, the epoch ticker, and the compiled-artifact cache:
//! components are compiled once per (component
//! SHA-256, Wasmtime version + engine configuration + CPU features) and
//! loaded from disk afterwards, never compiled on first use.

use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use wasmtime::component::Component;
use wasmtime::{Config, Engine, InstanceAllocationStrategy, OptLevel, PoolingAllocationConfig};

/// Epoch tick: deadlines are enforced to this granularity.
pub const TICK: Duration = Duration::from_millis(5);

/// Engine-wide settings.
#[derive(Debug, Clone)]
pub struct EngineOptions {
    /// Use the pooling allocator (falls back to on-demand if the address
    /// space reservation fails).
    pub pooling: bool,
    /// Pool slots: concurrent instances across all plugins.
    pub pool_instances: u32,
    /// Largest memory any plugin may ask for (`backend.limits.memoryMiB` is
    /// clamped to it).
    pub max_memory: usize,
    /// Bytes of each pooled memory kept resident (zeroed instead of
    /// decommitted) between instances.
    pub keep_resident: usize,
}

impl Default for EngineOptions {
    fn default() -> Self {
        EngineOptions {
            pooling: true,
            pool_instances: 128,
            max_memory: 1 << 30,
            keep_resident: 0,
        }
    }
}

/// The engine plus its epoch ticker (stopped on drop).
pub struct WasmEngine {
    pub engine: Engine,
    pub pooling: bool,
    pub max_memory: usize,
    /// Hex digest of the engine's compatibility hash: part of every cache key.
    pub fingerprint: String,
    stop: Arc<AtomicBool>,
}

impl Drop for WasmEngine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn base_config() -> Config {
    let mut c = Config::new();
    c.wasm_component_model(true)
        .epoch_interruption(true)
        .cranelift_opt_level(OptLevel::Speed)
        .max_wasm_stack(1 << 20)
        .parallel_compilation(true);
    c
}

struct ShaHasher(Sha256);

impl Hasher for ShaHasher {
    fn finish(&self) -> u64 {
        0
    }
    fn write(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

impl WasmEngine {
    pub fn new(options: &EngineOptions) -> wasmtime::Result<Arc<WasmEngine>> {
        let mut engine = None;
        let mut pooling = false;
        if options.pooling {
            let mut pool = PoolingAllocationConfig::new();
            pool.total_component_instances(options.pool_instances)
                .total_core_instances(options.pool_instances * 8)
                .total_memories(options.pool_instances * 2)
                .total_tables(options.pool_instances * 8)
                .max_memory_size(options.max_memory)
                .max_core_instances_per_component(32)
                .max_memories_per_component(4)
                .max_tables_per_component(16)
                .linear_memory_keep_resident(options.keep_resident);
            let mut c = base_config();
            c.allocation_strategy(InstanceAllocationStrategy::Pooling(pool));
            if let Ok(e) = Engine::new(&c) {
                engine = Some(e);
                pooling = true;
            }
        }
        let engine = match engine {
            Some(e) => e,
            None => Engine::new(&base_config())?,
        };
        let mut h = ShaHasher(Sha256::new());
        std::hash::Hash::hash(&engine.precompile_compatibility_hash(), &mut h);
        let fingerprint = hex(&h.0.finalize()[..8]);
        let stop = Arc::new(AtomicBool::new(false));
        let ticker = engine.clone();
        let stopped = stop.clone();
        std::thread::Builder::new()
            .name("atomo-wasm-epoch".into())
            .spawn(move || {
                while !stopped.load(Ordering::Relaxed) {
                    std::thread::sleep(TICK);
                    ticker.increment_epoch();
                }
            })?;
        Ok(Arc::new(WasmEngine {
            engine,
            pooling,
            max_memory: options.max_memory,
            fingerprint,
            stop,
        }))
    }

    /// `<dir>/<sha256[..16]>-<engine fingerprint>.cwasm`.
    pub fn artifact_path(&self, dir: &Path, sha: &[u8; 32]) -> PathBuf {
        dir.join(format!("{}-{}.cwasm", hex(&sha[..8]), self.fingerprint))
    }

    /// Load the cached artifact for `sha`, if any. A corrupt or incompatible
    /// file is deleted (and recompiled by the caller).
    pub fn load_cached(&self, dir: Option<&Path>, sha: &[u8; 32]) -> Option<Component> {
        let path = self.artifact_path(dir?, sha);
        if !path.is_file() {
            return None;
        }
        // SAFETY: the file was written by `compile_to_cache` from the
        // component with this SHA-256, for an engine with this fingerprint,
        // into the kernel's private cache directory. Wasmtime still checks
        // the header (version and configuration) before using it.
        match unsafe { Component::deserialize_file(&self.engine, &path) } {
            Ok(c) => Some(c),
            Err(_) => {
                let _ = std::fs::remove_file(&path);
                None
            }
        }
    }

    /// Compile (the expensive part, seconds for large components) and, with
    /// a cache directory, persist the artifact atomically.
    pub fn compile_to_cache(
        &self,
        dir: Option<&Path>,
        sha: &[u8; 32],
        bytes: &[u8],
    ) -> wasmtime::Result<(Component, Duration)> {
        let started = Instant::now();
        let artifact = self.engine.precompile_component(bytes)?;
        let took = started.elapsed();
        if let Some(dir) = dir {
            let _ = std::fs::create_dir_all(dir);
            let path = self.artifact_path(dir, sha);
            let tmp = path.with_extension(format!("tmp{}", std::process::id()));
            if std::fs::write(&tmp, &artifact).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
            // Older artifacts of the same component (other engine versions)
            // are dead weight now.
            let prefix = hex(&sha[..8]);
            if let Ok(entries) = std::fs::read_dir(dir) {
                for e in entries.flatten() {
                    let name = e.file_name().to_string_lossy().into_owned();
                    if name.starts_with(&prefix) && e.path() != path && name.ends_with(".cwasm") {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
        // SAFETY: `artifact` was produced by this engine just now.
        let component = unsafe { Component::deserialize(&self.engine, &artifact)? };
        Ok((component, took))
    }
}
