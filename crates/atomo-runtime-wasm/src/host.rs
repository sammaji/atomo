//! [`WasmHost`]: the kernel's runtime host for `wasm` backends.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use atomo_auth::http::{HttpClient, HttpOptions};
use atomo_kernel::atomo_manifest::{BackendRuntime, Manifest};
use atomo_kernel::{ActivationContext, KernelError, KernelResult, RuntimeHost};
use atomo_thumbnails::{GeneratorSpec, Thumbnails, GENERATORS_POINT};
use atomo_vfs::container::{ContainerSpec, CONTAINERS_POINT};
use atomo_vfs::{Capabilities, Vfs};
use parking_lot::Mutex;
use serde_json::Value;
use wasmtime::component::Component;

use crate::check::{self, World};
use crate::engine::{self, EngineOptions, WasmEngine};
use crate::limits::Limits;
use crate::log::{stderr_log, LogSink};
use crate::net::NetHost;
use crate::package::{invalid, read_component, Package};
use crate::provider::PROVIDERS_POINT;
use crate::runtime::{self, PluginRuntime};
use crate::store::Quotas;
use crate::{container, provider, thumbnail};

/// Host-wide configuration.
#[derive(Clone)]
pub struct WasmConfig {
    pub engine: EngineOptions,
    pub quotas: Quotas,
    pub log: LogSink,
    /// Where compiled artifacts go when the kernel has no cache directory
    /// (`None` keeps them in memory only).
    pub cache_dir: Option<PathBuf>,
    /// The HTTPS client of networked worlds.
    pub http: HttpOptions,
}

impl Default for WasmConfig {
    fn default() -> Self {
        WasmConfig {
            engine: EngineOptions::default(),
            quotas: Quotas::default(),
            log: stderr_log(),
            cache_dir: None,
            http: HttpOptions::default(),
        }
    }
}

/// One `atomo.vfs/providers` contribution, as the runtime host reads it.
#[derive(serde::Deserialize)]
struct ProviderContribution {
    scheme: String,
    #[serde(default)]
    capabilities: Vec<String>,
}

/// URI schemes as RFC 3986 spells them, lowercase.
fn valid_scheme(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+-.".contains(c))
}

struct Loaded {
    runtime: Arc<PluginRuntime>,
    generators: Vec<String>,
    schemes: Vec<String>,
    thumbnails: Option<Arc<Thumbnails>>,
    vfs: Option<Arc<Vfs>>,
}

struct Inner {
    config: WasmConfig,
    engine: OnceLock<Result<Arc<WasmEngine>, String>>,
    bundled: Mutex<HashMap<String, Arc<[u8]>>>,
    memo: Arc<Mutex<HashMap<[u8; 32], Component>>>,
    plugins: Mutex<HashMap<String, Loaded>>,
    /// Schemes this host registered (containers, providers), and for which
    /// plugin.
    schemes: Mutex<HashMap<String, String>>,
}

/// The `wasm` [`RuntimeHost`]. Cheap to clone.
#[derive(Clone)]
pub struct WasmHost(Arc<Inner>);

impl Default for WasmHost {
    fn default() -> Self {
        WasmHost::new(WasmConfig::default())
    }
}

impl WasmHost {
    pub fn new(config: WasmConfig) -> WasmHost {
        WasmHost(Arc::new(Inner {
            config,
            engine: OnceLock::new(),
            bundled: Mutex::new(HashMap::new()),
            memo: Arc::new(Mutex::new(HashMap::new())),
            plugins: Mutex::new(HashMap::new()),
            schemes: Mutex::new(HashMap::new()),
        }))
    }

    /// Provide a plugin's component bytes (first-party plugins compiled into
    /// the binary; their manifests have no package directory).
    pub fn bundle(&self, plugin_id: &str, bytes: &'static [u8]) -> &Self {
        self.0
            .bundled
            .lock()
            .insert(plugin_id.to_owned(), Arc::from(bytes));
        self
    }

    /// Bundle a first-party package: its manifest (registered by the caller
    /// with the kernel as `Tier::Core`) and component bytes. Returns the ID.
    pub fn bundle_package(&self, manifest: &str, bytes: &'static [u8]) -> Option<String> {
        let id = serde_json::from_str::<Value>(manifest)
            .ok()?
            .get("id")?
            .as_str()?
            .to_owned();
        self.bundle(&id, bytes);
        Some(id)
    }

    /// The engine, created on first use (no WASM plugin, no engine).
    pub fn engine(&self) -> Result<Arc<WasmEngine>, String> {
        self.0
            .engine
            .get_or_init(|| WasmEngine::new(&self.0.config.engine).map_err(|e| format!("{e:#}")))
            .clone()
    }

    /// The runtime of an active plugin.
    pub fn runtime(&self, plugin_id: &str) -> Option<Arc<PluginRuntime>> {
        self.0
            .plugins
            .lock()
            .get(plugin_id)
            .map(|l| l.runtime.clone())
    }

    /// Read and check a package: the component check without the kernel.
    pub fn inspect(&self, manifest: &Manifest, dir: Option<&Path>) -> Result<Package, String> {
        let id = manifest.id.clone();
        let backend = manifest
            .backend
            .as_ref()
            .filter(|b| b.runtime == BackendRuntime::Wasm)
            .ok_or("no `wasm` backend")?;
        let bundled = self.0.bundled.lock().get(&id).cloned();
        let bytes: Arc<[u8]> = match bundled {
            Some(b) => b,
            None => {
                let module = backend
                    .module
                    .as_deref()
                    .ok_or("backend.module is required")?;
                let dir = dir.ok_or("no package directory and no bundled component")?;
                read_component(dir, module)?
            }
        };
        let (world, surface) =
            check::check(&bytes, &backend.implements).map_err(|e| e.to_string())?;
        check::check_contributions(world, manifest.contributes.keys())
            .map_err(|e| e.to_string())?;
        if let Some(cmds) = manifest
            .contributes
            .get("commands")
            .and_then(Value::as_array)
        {
            if cmds
                .iter()
                .any(|c| c.get("handler").and_then(Value::as_str) != Some("frontend"))
            {
                return Err(
                    "backend command handlers are not available to WASM plugins in API 0.1".into(),
                );
            }
        }
        let max = self
            .engine()
            .map(|e| e.max_memory)
            .unwrap_or(self.0.config.engine.max_memory);
        Ok(Package {
            id,
            world,
            sha256: engine::sha256(&bytes),
            bytes,
            surface,
            limits: Limits::from_manifest(backend.limits.as_ref(), backend.concurrency, max),
        })
    }

    /// Prepare a checked package (load the cached artifact or compile in the
    /// background) without registering anything: for tests and the
    /// conformance kits.
    pub fn load(
        &self,
        package: &Package,
        cache_dir: Option<PathBuf>,
        rt: tokio::runtime::Handle,
    ) -> Result<Arc<PluginRuntime>, String> {
        let engine = self.engine()?;
        Ok(PluginRuntime::start(
            &package.id,
            package.world,
            package.sha256,
            runtime::Source {
                bytes: package.bytes.clone(),
                cache_dir: cache_dir.or_else(|| self.0.config.cache_dir.clone()),
            },
            package.limits.clone(),
            self.0.config.quotas.clone(),
            engine,
            self.0.memo.clone(),
            self.0.config.log.clone(),
            rt,
        ))
    }

    /// Reserve `schemes` for `plugin`: valid names nobody else serves
    /// (`file`, another plugin's scheme).
    fn claim_schemes(&self, plugin: &str, vfs: &Vfs, schemes: &[String]) -> KernelResult<()> {
        let mut owners = self.0.schemes.lock();
        for scheme in schemes {
            if !valid_scheme(scheme) {
                return Err(invalid(plugin, format!("`{scheme}` is not a URI scheme")));
            }
            let ours = owners.get(scheme).is_some_and(|p| p == plugin);
            if vfs.provider(scheme).is_some() && !ours {
                return Err(invalid(
                    plugin,
                    format!("scheme `{scheme}` already has a provider"),
                ));
            }
        }
        for scheme in schemes {
            owners.insert(scheme.clone(), plugin.to_owned());
        }
        Ok(())
    }

    fn contributions<T: serde::de::DeserializeOwned>(
        manifest: &Manifest,
        point: &str,
    ) -> Result<Vec<T>, KernelError> {
        manifest
            .contributes
            .get(point)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|v| {
                serde_json::from_value(v.clone())
                    .map_err(|e| invalid(&manifest.id, format!("{point}: {e}")))
            })
            .collect()
    }
}

impl RuntimeHost for WasmHost {
    fn runtime(&self) -> BackendRuntime {
        BackendRuntime::Wasm
    }

    fn activate(
        &self,
        manifest: &Manifest,
        dir: Option<&Path>,
        ctx: &mut ActivationContext<'_>,
    ) -> KernelResult<()> {
        let id = manifest.id.clone();
        let package = self.inspect(manifest, dir).map_err(|e| invalid(&id, e))?;
        let cache = ctx.cache_dir().map(|d| d.join("wasm"));
        let runtime = self
            .load(&package, cache, ctx.runtime().clone())
            .map_err(|e| KernelError::new("unavailable", format!("{id}: {e}")))?;

        let mut loaded = Loaded {
            runtime: runtime.clone(),
            generators: Vec::new(),
            schemes: Vec::new(),
            thumbnails: None,
            vfs: None,
        };
        let owned = |thing: &str| {
            if atomo_kernel::atomo_manifest::has_prefix(thing, &id) {
                Ok(())
            } else {
                Err(invalid(
                    &id,
                    format!("`{thing}` must be prefixed with `{id}.`"),
                ))
            }
        };
        match package.world {
            World::Thumbnailer => {
                let specs: Vec<GeneratorSpec> = Self::contributions(manifest, GENERATORS_POINT)?;
                let thumbs = ctx
                    .service::<Thumbnails>()
                    .map_err(|_| invalid(&id, "declare a dependency on `atomo.thumbnails`"))?;
                for spec in &specs {
                    owned(&spec.id)?;
                }
                for spec in specs {
                    thumbs.register(Arc::new(thumbnail::WasmGenerator::new(
                        spec.id.clone(),
                        runtime.clone(),
                    )));
                    loaded.generators.push(spec.id);
                }
                loaded.thumbnails = Some(thumbs);
            }
            World::ContainerProvider01 | World::ContainerProvider => {
                let specs: Vec<ContainerSpec> = Self::contributions(manifest, CONTAINERS_POINT)?;
                let vfs = ctx
                    .service::<Vfs>()
                    .map_err(|_| invalid(&id, "declare a dependency on `atomo.vfs`"))?;
                for spec in &specs {
                    owned(&spec.id)?;
                    if spec.writable {
                        return Err(invalid(
                            &id,
                            format!("{}: writable containers are not supported yet", spec.id),
                        ));
                    }
                }
                let schemes: Vec<String> = specs.into_iter().map(|s| s.scheme).collect();
                self.claim_schemes(&id, &vfs, &schemes)?;
                let backend = Arc::new(container::WasmContainer::new(runtime.clone()));
                for scheme in schemes {
                    if !loaded.schemes.contains(&scheme) {
                        atomo_vfs::container::register(&vfs, &scheme, backend.clone());
                        loaded.schemes.push(scheme);
                    }
                }
                loaded.vfs = Some(vfs);
            }
            World::VfsProvider => {
                let specs: Vec<ProviderContribution> =
                    Self::contributions(manifest, PROVIDERS_POINT)?;
                let vfs = ctx
                    .service::<Vfs>()
                    .map_err(|_| invalid(&id, "declare a dependency on `atomo.vfs`"))?;
                if specs.is_empty() {
                    return Err(invalid(&id, format!("contributes no `{PROVIDERS_POINT}`")));
                }
                let schemes: Vec<String> = specs.iter().map(|s| s.scheme.clone()).collect();
                self.claim_schemes(&id, &vfs, &schemes)?;
                let kernel = ctx.kernel();
                let http = HttpClient::new(kernel.broker().clone(), self.0.config.http.clone());
                runtime.connect(Arc::new(NetHost::new(&id, kernel, Arc::new(http))));
                let declared = specs.iter().fold(Capabilities::NONE, |caps, s| {
                    caps | Capabilities::from_names(s.capabilities.iter().map(String::as_str))
                });
                let session = provider::Session::new(runtime.clone(), declared);
                for scheme in schemes {
                    if !loaded.schemes.contains(&scheme) {
                        vfs.register(Arc::new(provider::WasmProvider::new(
                            &scheme,
                            session.clone(),
                        )));
                        loaded.schemes.push(scheme);
                    }
                }
                loaded.vfs = Some(vfs);
            }
        }
        // A cache miss compiles in the background; if that (or linking)
        // fails, the plugin fails instead of staying active and refusing every call.
        let (kernel, activation) = (ctx.kernel(), ctx.cancellation());
        let plugin = id.clone();
        ctx.spawn(async move {
            if let Err(runtime::GuestError::Unavailable { message, .. }) = runtime.prepared().await
            {
                kernel.report_failure(&plugin, &activation, message);
            }
        });
        self.0.plugins.lock().insert(id, loaded);
        Ok(())
    }

    fn deactivate(&self, plugin_id: &str) {
        let Some(loaded) = self.0.plugins.lock().remove(plugin_id) else {
            return;
        };
        if let Some(t) = &loaded.thumbnails {
            for g in &loaded.generators {
                t.unregister(g);
            }
        }
        if let Some(vfs) = &loaded.vfs {
            let mut schemes = self.0.schemes.lock();
            for s in &loaded.schemes {
                if schemes.get(s).is_some_and(|p| p == plugin_id) {
                    schemes.remove(s);
                    vfs.unregister(s);
                }
            }
        }
    }
}
