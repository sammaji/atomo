//! Previewer contributions and how they are read from the registry.

use atomo_kernel::{RegistrySnapshot, Tier};
use atomo_types::{Priority, Rankable, Selector};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::PREVIEWERS_POINT;

/// How a previewer renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum PreviewRender {
    InRealm,
    Sandbox,
    Webview,
}

/// Where a previewer can appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum PreviewSurface {
    Pane,
    Quicklook,
    Tab,
}

fn all_surfaces() -> Vec<PreviewSurface> {
    vec![
        PreviewSurface::Pane,
        PreviewSurface::Quicklook,
        PreviewSurface::Tab,
    ]
}

/// One `atomo.preview/previewers` contribution.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Previewer {
    pub id: String,
    pub title: String,
    pub selector: Selector,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default = "all_surfaces")]
    pub surfaces: Vec<PreviewSurface>,
    pub render: PreviewRender,
    #[serde(default)]
    pub max_size: Option<u64>,
    #[serde(default)]
    pub streaming: bool,
    #[serde(skip)]
    pub plugin: String,
    #[serde(skip, default = "core")]
    pub tier: Tier,
}

fn core() -> Tier {
    Tier::Core
}

impl Rankable for Previewer {
    fn id(&self) -> &str {
        &self.id
    }
    fn selector(&self) -> &Selector {
        &self.selector
    }
    fn priority(&self) -> Priority {
        self.priority
    }
    fn tier(&self) -> Tier {
        self.tier
    }
}

/// Previewers from the registry in activation order; a repeated ID replaces the earlier one.
pub fn previewers_from(registry: &RegistrySnapshot) -> Vec<Previewer> {
    let mut out: Vec<Previewer> = Vec::new();
    for c in registry.contributions(PREVIEWERS_POINT) {
        let tier = registry
            .plugin(&c.plugin)
            .map_or(Tier::Community, |p| p.tier);
        for v in c.value.as_array().into_iter().flatten() {
            let Ok(mut p) = serde_json::from_value::<Previewer>(v.clone()) else {
                continue;
            };
            if p.selector.validate().is_err() {
                continue;
            }
            p.tier = tier;
            p.plugin = c.plugin.clone();
            match out.iter_mut().find(|x| x.id == p.id) {
                Some(slot) => *slot = p,
                None => out.push(p),
            }
        }
    }
    out
}
