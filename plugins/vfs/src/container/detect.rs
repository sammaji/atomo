//! Detection: which container (if any) a file opens as, ranked over the
//! `atomo.vfs/containers` contributions.

use std::sync::Arc;

use atomo_kernel::{ActivationContext, Kernel, Tier};
use atomo_protocol::{UriParams, UriResult};
use atomo_types::{rank, Associations, Candidate, Priority, ResourceInfo, Selector, Types};
use serde::Deserialize;
use url::Url;

use super::CONTAINERS_POINT;
use crate::{uri, EntryKind, Vfs, VfsResult};

/// One `atomo.vfs/containers` contribution.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerSpec {
    pub id: String,
    pub scheme: String,
    pub selector: Selector,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub writable: bool,
}

/// The container contributions of a registry, as ranking candidates.
pub fn specs(kernel: &Kernel) -> Vec<Candidate<ContainerSpec>> {
    let registry = kernel.registry();
    let mut out = Vec::new();
    for c in registry.contributions(CONTAINERS_POINT) {
        let tier = registry
            .plugin(&c.plugin)
            .map_or(Tier::Community, |p| p.tier);
        for v in c.value.as_array().into_iter().flatten() {
            let Ok(spec) = serde_json::from_value::<ContainerSpec>(v.clone()) else {
                continue;
            };
            if spec.selector.validate().is_err() {
                continue;
            }
            out.push(Candidate {
                id: spec.id.clone(),
                selector: spec.selector.clone(),
                priority: spec.priority,
                tier,
                value: spec,
            });
        }
    }
    out
}

/// The root of the best container for the file at `uri`, if a registered
/// container provider's selector matches it; `None` for directories and
/// files no container claims.
pub async fn container_for(
    vfs: &Vfs,
    candidates: &[Candidate<ContainerSpec>],
    types: Option<&Types>,
    uri: &str,
) -> VfsResult<Option<Url>> {
    let url = vfs.canonicalize(uri)?;
    let entry = vfs.stat(&url).await?;
    if entry.kind != EntryKind::File {
        return Ok(None);
    }
    let name = uri::file_name(&url).unwrap_or_default();
    let mime = types.map(|t| t.detect(&name, false).mime);
    let mut info = ResourceInfo::new(&name, EntryKind::File)
        .scheme(url.scheme())
        .size(entry.size);
    if let Some(m) = mime.as_deref() {
        info = info.mime(m);
    }
    if let Some(t) = types {
        info = info.types(t);
    }
    let live: Vec<_> = candidates
        .iter()
        .filter(|c| vfs.provider(&c.value.scheme).is_some())
        .cloned()
        .collect();
    let best = rank(&live, &info, &Associations::default())
        .into_iter()
        .next()
        .map(|r| r.candidate.value.scheme.clone());
    match best {
        Some(scheme) => Ok(Some(uri::container_uri(&scheme, &url, "/")?)),
        None => Ok(None),
    }
}

/// `vfs.containerFor {uri}` → `{uri}` (the container root) or `{uri: null}`.
/// The shell calls it on open, before falling back to `atomo.os.open`.
pub(crate) fn register_methods(ctx: &mut ActivationContext<'_>, vfs: Arc<Vfs>) {
    let kernel = ctx.kernel();
    ctx.method("vfs.containerFor", move |_, p: UriParams| {
        let (vfs, kernel) = (vfs.clone(), kernel.clone());
        async move {
            let types = kernel.service::<Types>();
            let found = container_for(&vfs, &specs(&kernel), types.as_deref(), &p.uri).await?;
            Ok(UriResult {
                uri: found.map(Into::into),
            })
        }
    });
}
