//! The native plugin: provides the [`Types`] service and its protocol methods.

use std::sync::Arc;

use atomo_kernel::{ActivationContext, KernelResult, NativePlugin};
use serde::Deserialize;
use serde_json::Value;
use ts_rs::TS;

use crate::Types;

/// One item for `types.detect`.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DetectItem {
    pub name: String,
    #[serde(default)]
    #[ts(optional)]
    pub is_dir: Option<bool>,
}

/// `types.detect {items}` → `TypeInfo[]` (same order).
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DetectParams {
    pub items: Vec<DetectItem>,
}

pub struct TypesPlugin;

impl NativePlugin for TypesPlugin {
    fn manifest(&self) -> &'static str {
        include_str!("../atomo-plugin.json")
    }

    fn activate(&self, ctx: &mut ActivationContext<'_>) -> KernelResult<()> {
        let types = Arc::new(Types::from_registry(&ctx.registry()));
        ctx.provide(types.clone());

        let t = types.clone();
        ctx.method("types.detect", move |_, params: DetectParams| {
            let table = t.table();
            async move {
                Ok(params
                    .items
                    .iter()
                    .map(|i| table.detect(&i.name, i.is_dir.unwrap_or(false)))
                    .collect::<Vec<_>>())
            }
        });
        let t = types.clone();
        ctx.method("types.definitions", move |_, _: Value| {
            let table = t.table();
            async move { Ok(table.definitions().to_vec()) }
        });

        let kernel = ctx.kernel();
        let mut changes = kernel.events().subscribe(vec!["registry.changed".into()]);
        ctx.spawn(async move {
            while changes.recv().await.is_some() {
                types.reload(&kernel.registry());
            }
        });
        Ok(())
    }
}
