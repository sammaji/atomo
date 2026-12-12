//! The generator contract and the `atomo.thumbnails/generators` contributions
//! that bind generators to the files they handle.

use std::sync::Arc;

use atomo_kernel::{RegistrySnapshot, Tier};
use atomo_types::{Priority, Rankable, Selector};
use atomo_vfs::{Entry, Url, Vfs};
use serde::Deserialize;

use crate::{BoxFuture, Thumb, GENERATORS_POINT};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ThumbError {
    /// This generator can't do this resource; the next ranked one is tried.
    #[error("not applicable: {0}")]
    NotApplicable(String),
    #[error("the file is too large to thumbnail")]
    TooLarge,
    #[error("could not make a thumbnail: {0}")]
    Decode(String),
    #[error("I/O error: {0}")]
    Io(String),
    #[error("thumbnail generation timed out")]
    Timeout,
    #[error("cancelled")]
    Cancelled,
}

/// What a generator is asked to thumbnail.
#[derive(Clone)]
pub struct GenInput {
    pub uri: Url,
    pub entry: Entry,
    /// Fit the result into `edge`×`edge` device pixels.
    pub edge: u32,
    /// The contribution's `maxSize`, if any.
    pub max_input: Option<u64>,
    pub vfs: Arc<Vfs>,
}

/// A native thumbnail generator, bound to the contribution with the same ID.
pub trait Generator: Send + Sync + 'static {
    fn id(&self) -> &str;
    /// Part of the cache key: bump it when output changes.
    fn version(&self) -> u32;
    fn generate<'a>(&'a self, input: &'a GenInput) -> BoxFuture<'a, Result<Thumb, ThumbError>>;
}

/// One `atomo.thumbnails/generators` contribution.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratorSpec {
    pub id: String,
    pub selector: Selector,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub max_size: Option<u64>,
    #[serde(skip, default = "core_tier")]
    pub tier: Tier,
}

fn core_tier() -> Tier {
    Tier::Core
}

impl Rankable for GeneratorSpec {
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

/// Generator contributions in activation order; a repeated ID replaces the earlier one.
pub fn specs_from(registry: &RegistrySnapshot) -> Vec<GeneratorSpec> {
    let mut out: Vec<GeneratorSpec> = Vec::new();
    for c in registry.contributions(GENERATORS_POINT) {
        let tier = registry
            .plugin(&c.plugin)
            .map_or(Tier::Community, |p| p.tier);
        for v in c.value.as_array().into_iter().flatten() {
            let Ok(mut s) = serde_json::from_value::<GeneratorSpec>(v.clone()) else {
                continue;
            };
            if s.selector.validate().is_err() {
                continue;
            }
            s.tier = tier;
            match out.iter_mut().find(|x| x.id == s.id) {
                Some(slot) => *slot = s,
                None => out.push(s),
            }
        }
    }
    out
}

/// This plugin's own contributions, as declared in its manifest.
pub fn builtin_specs() -> Vec<GeneratorSpec> {
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../atomo-plugin.json")).expect("valid manifest");
    serde_json::from_value(manifest["contributes"][GENERATORS_POINT].clone())
        .expect("valid built-in generators")
}
