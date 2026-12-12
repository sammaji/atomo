//! `OpsPlugin` wires the [`Ops`] engine to the kernel: the service, the
//! `atomo.ops.*` commands, the `ops.*` / `jobs.*` protocol methods, events and
//! context keys.

mod commands;
mod methods;
mod params;

use std::collections::HashMap;
use std::sync::Arc;

use atomo_kernel::{ActivationContext, CallContext, Kernel, KernelResult, NativePlugin};
use atomo_vfs::Vfs;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::access::BrokerAccess;
use crate::engine::{Ops, OpsConfig};
use crate::hooks::{HookSpec, HOOKS_POINT};
use crate::planner::Template;

pub use params::{ActivityParams, JobIdParams, JobsResolveParams, OpsApplyParams, OpsPlanParams};

pub const TEMPLATES_POINT: &str = "atomo.ops/templates";

pub struct OpsPlugin;

/// `atomo.ops/hooks` contributions, with `~` expanded in selector globs.
fn hook_specs(kernel: &Kernel) -> Vec<HookSpec> {
    let home = dirs::home_dir().map(|h| h.to_string_lossy().replace('\\', "/"));
    let mut out = Vec::new();
    for c in kernel.registry().contributions(HOOKS_POINT) {
        for v in c.value.as_array().into_iter().flatten() {
            let Ok(mut spec) = serde_json::from_value::<HookSpec>(v.clone()) else {
                continue;
            };
            spec.plugin = c.plugin.clone();
            if let (Some(sel), Some(home)) = (&mut spec.selector, &home) {
                for g in &mut sel.globs {
                    if let Some(rest) = g.strip_prefix('~') {
                        *g = format!("{home}{rest}");
                    }
                }
                if sel.validate().is_err() {
                    spec.selector = None;
                }
            }
            out.push(spec);
        }
    }
    out
}

/// `atomo.ops/templates` contributions by ID.
fn templates(kernel: &Kernel) -> HashMap<String, Template> {
    #[derive(Deserialize)]
    struct Decl {
        id: String,
        name: String,
        #[serde(default)]
        content: String,
    }
    let mut out = HashMap::new();
    for c in kernel.registry().contributions(TEMPLATES_POINT) {
        for v in c.value.as_array().into_iter().flatten() {
            if let Ok(d) = serde_json::from_value::<Decl>(v.clone()) {
                out.insert(
                    d.id,
                    Template {
                        name: d.name,
                        content: d.content,
                    },
                );
            }
        }
    }
    out
}

impl NativePlugin for OpsPlugin {
    fn manifest(&self) -> &'static str {
        include_str!("../../atomo-plugin.json")
    }

    fn activate(&self, ctx: &mut ActivationContext<'_>) -> KernelResult<()> {
        let vfs = ctx.service::<Vfs>()?;
        let kernel = ctx.kernel();
        let plugin = ctx.plugin_id().to_owned();

        // `context.set` is async: send context keys through one queue so
        // they arrive in order.
        let (ctx_tx, mut ctx_rx) = mpsc::unbounded_channel::<(String, Value)>();
        {
            let (k, plugin) = (kernel.clone(), plugin.clone());
            ctx.spawn(async move {
                while let Some((key, value)) = ctx_rx.recv().await {
                    let params = json!({ "plugin": plugin, "key": format!("plugin.{plugin}.{key}"), "value": value });
                    let _ = k.call(CallContext::default(), "context.set", params).await;
                }
            });
        }
        let config = OpsConfig {
            data_dir: ctx.data_dir(),
            settings: {
                let k = kernel.clone();
                Arc::new(move |key| k.setting(key))
            },
            publish: {
                let (k, plugin) = (kernel.clone(), plugin.clone());
                Arc::new(move |topic, payload| {
                    let _ = k.publish(&plugin, topic, payload);
                })
            },
            context: Arc::new(move |key, value| {
                let _ = ctx_tx.send((key.to_owned(), value));
            }),
            hook_specs: {
                let k = kernel.clone();
                Some(Arc::new(move || hook_specs(&k)))
            },
            runtime: ctx.runtime().clone(),
        };
        let ops = Ops::new(vfs.clone(), config)?;
        ops.set_templates(templates(&kernel));
        ops.set_access(Arc::new(BrokerAccess {
            vfs,
            broker: kernel.broker().clone(),
        }));
        ctx.provide(Arc::new(ops.clone()));
        {
            let (ops, cancel) = (ops.clone(), ctx.cancellation());
            ctx.runtime().spawn(async move {
                cancel.cancelled().await;
                ops.shutdown();
            });
        }

        commands::register(ctx, &ops)?;
        methods::register(ctx, &ops);
        Ok(())
    }
}
