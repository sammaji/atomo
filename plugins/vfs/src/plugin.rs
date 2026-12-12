//! `VfsPlugin`: provides the [`Vfs`] service, the `vfs.*` protocol methods and
//! the coalesced `vfs.changed` event.

use std::collections::BTreeMap;
use std::sync::Arc;

use atomo_kernel::{ActivationContext, Kernel, KernelResult, NativePlugin};
use atomo_protocol::{ProviderInfo, UriParams, UriResult, UriSegment, VfsEntry};
use serde::Deserialize;
use serde_json::Value;
use url::Url;

use crate::changes::forward_changes;
use crate::{uri, Capabilities, Entry, Vfs};

pub struct VfsPlugin;

impl NativePlugin for VfsPlugin {
    fn manifest(&self) -> &'static str {
        include_str!("../atomo-plugin.json")
    }

    fn activate(&self, ctx: &mut ActivationContext<'_>) -> KernelResult<()> {
        let vfs = Arc::new(Vfs::new());
        ctx.provide(vfs.clone());

        // `fs.*` rights for the broker, and `vfs.stat/list/read` for plugins
        // (in the caller's scope; the shell's calls are the user's).
        let kernel = ctx.kernel();
        let mut own = kernel.plugin_dirs();
        own.extend(
            [&kernel.config().data_dir, &kernel.config().config_dir]
                .into_iter()
                .flatten()
                .cloned(),
        );
        let deny = crate::rights::Denylist::new(dirs::home_dir().as_deref(), &own);
        ctx.define_rights(Arc::new(crate::rights::FsRights::new(vfs.clone(), deny)))?;
        crate::scoped::register_api(ctx, vfs.clone());

        let v = vfs.clone();
        let kernel = ctx.kernel();
        ctx.method("vfs.providers", move |_, _: Value| {
            let (v, k) = (v.clone(), kernel.clone());
            async move { Ok(providers(&v, &k)) }
        });

        ctx.method("vfs.canonicalize", move |_, p: UriParams| async move {
            Ok(UriResult {
                uri: Some(uri::canonicalize(&p.uri)?.into()),
            })
        });

        ctx.method("vfs.parent", move |_, p: UriParams| async move {
            Ok(UriResult {
                uri: uri::parent(&uri::canonicalize(&p.uri)?).map(Into::into),
            })
        });

        let v = vfs.clone();
        let kernel = ctx.kernel();
        ctx.method("vfs.segments", move |_, p: UriParams| {
            let (v, k) = (v.clone(), kernel.clone());
            async move {
                let url = uri::canonicalize(&p.uri)?;
                let mut crumbs = uri::segments(&url);
                // A bare `/` root of a non-local provider reads better as its label.
                if let Some(root) = crumbs.first_mut() {
                    if root.label == "/" && root.uri.scheme() != "file" {
                        if let Some(info) = providers(&v, &k)
                            .into_iter()
                            .find(|i| i.scheme == root.uri.scheme())
                        {
                            root.label = info.label;
                        }
                    }
                }
                Ok(crumbs
                    .into_iter()
                    .map(|s| UriSegment {
                        label: s.label,
                        uri: s.uri.into(),
                    })
                    .collect::<Vec<_>>())
            }
        });

        let kernel = ctx.kernel();
        let plugin = ctx.plugin_id().to_owned();
        ctx.spawn(forward_changes(kernel, plugin, vfs.changes()));
        crate::container::register_methods(ctx, vfs.clone());
        Ok(())
    }
}

/// An entry as protocol JSON.
pub fn entry_json(uri: &Url, e: &Entry, symlink_target: Option<String>) -> VfsEntry {
    VfsEntry {
        uri: uri.to_string(),
        name: e.name.to_string(),
        kind: e.kind,
        size: e.size as f64,
        modified: e.modified_ms as f64,
        created: e.created_ms as f64,
        version: format!("{:016x}", e.version),
        hidden: e.hidden,
        readonly: e.readonly,
        executable: e.executable,
        placeholder: e.placeholder,
        link_to_dir: e.link_to_dir,
        symlink_target,
    }
}

/// One `atomo.vfs/providers` contribution.
#[derive(Deserialize)]
struct ProviderContribution {
    scheme: String,
    label: Option<String>,
    icon: Option<String>,
    #[serde(default)]
    capabilities: Vec<String>,
    watch: Option<String>,
    #[serde(default, rename = "virtual")]
    is_virtual: bool,
}

/// Registered providers merged with `atomo.vfs/providers` contributions.
fn providers(vfs: &Vfs, kernel: &Kernel) -> Vec<ProviderInfo> {
    let mut out: BTreeMap<String, ProviderInfo> = BTreeMap::new();
    for c in kernel.registry().contributions("atomo.vfs/providers") {
        let items = match &c.value {
            Value::Array(items) => items.clone(),
            v => vec![v.clone()],
        };
        for item in items {
            let Ok(p) = serde_json::from_value::<ProviderContribution>(item) else {
                continue;
            };
            out.entry(p.scheme.clone()).or_insert(ProviderInfo {
                label: p.label.unwrap_or_else(|| p.scheme.clone()),
                scheme: p.scheme,
                icon: p.icon,
                capabilities: p.capabilities,
                watch: p.watch.unwrap_or_else(|| "none".into()),
                is_virtual: p.is_virtual,
                available: false,
                plugin: Some(c.plugin.clone()),
            });
        }
    }
    for (scheme, caps) in vfs.providers() {
        let info = out
            .entry(scheme.to_owned())
            .or_insert_with(|| ProviderInfo {
                scheme: scheme.to_owned(),
                label: scheme.to_owned(),
                icon: None,
                capabilities: vec![],
                watch: String::new(),
                is_virtual: false,
                available: true,
                plugin: None,
            });
        info.available = true;
        info.capabilities = caps.names().into_iter().map(str::to_owned).collect();
        if info.watch.is_empty() || (info.watch == "none" && caps.contains(Capabilities::WATCH)) {
            info.watch = if caps.contains(Capabilities::WATCH) {
                "native"
            } else {
                "none"
            }
            .into();
        }
    }
    out.into_values().collect()
}
