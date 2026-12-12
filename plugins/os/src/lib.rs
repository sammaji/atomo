//! `atomo.os`: integration with the desktop operating system.
//!
//! Commands act on the selection (`file:` URIs): `atomo.os.open` (default
//! app), `atomo.os.reveal`, `atomo.os.openWith {app}` and
//! `atomo.os.openTerminal`. Methods: `os.openers {uris}`, `os.paths {uris}`
//! and `os.platform`. Extension point: `atomo.os/openers`.
//!
//! Launching runs code, so `open`, `openWith` and `openTerminal` require a
//! trusted user gesture, and `open` refuses with `wouldExecute` when an item
//! would run as a program (see [`exec`]); the shell asks the user and
//! re-invokes with `confirmExecute: true`. Nothing goes through a shell (see
//! [`launch`]). Reveal is harmless and needs no gesture.

mod exec;
mod launch;
mod openers;
mod platform;
mod resolver;
mod service;

use std::sync::Arc;

use atomo_kernel::{ActivationContext, Invocation, KernelResult, NativePlugin};
use atomo_types::{Associations, Types};
use serde_json::Value;

use launch::SystemLauncher;
use openers::openers_from;
use platform::{platform_info, Platform};
use resolver::SystemResolver;
pub use service::Os;
use service::{native_paths, OpenArgs, OpenWithArgs, UrisParams};

const ASSOCIATIONS_SETTING: &str = "os.openers.associations";

async fn blocking<R: Send + 'static>(
    f: impl FnOnce() -> KernelResult<R> + Send + 'static,
) -> KernelResult<R> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| atomo_kernel::KernelError::internal(e.to_string()))?
}

pub struct OsPlugin;

impl NativePlugin for OsPlugin {
    fn manifest(&self) -> &'static str {
        include_str!("../atomo-plugin.json")
    }

    fn activate(&self, ctx: &mut ActivationContext<'_>) -> KernelResult<()> {
        let os = Arc::new(Os::new(
            Platform::current(),
            Arc::new(SystemLauncher),
            Arc::new(SystemResolver::default()),
            ctx.service::<Types>()?,
            openers_from(&ctx.registry()),
        ));
        ctx.provide(os.clone());

        let o = os.clone();
        ctx.command("atomo.os.open", move |inv: Invocation, args: OpenArgs| {
            let o = o.clone();
            blocking(move || o.open(&inv, &args))
        })?;
        let o = os.clone();
        ctx.command("atomo.os.reveal", move |inv: Invocation, _: Value| {
            let o = o.clone();
            blocking(move || o.reveal(&inv))
        })?;
        let o = os.clone();
        ctx.command(
            "atomo.os.openWith",
            move |inv: Invocation, args: OpenWithArgs| {
                let o = o.clone();
                blocking(move || o.open_with(&inv, &args))
            },
        )?;
        let o = os.clone();
        ctx.command("atomo.os.openTerminal", move |inv: Invocation, _: Value| {
            let o = o.clone();
            blocking(move || o.open_terminal(&inv))
        })?;

        let o = os.clone();
        let kernel = ctx.kernel();
        ctx.method("os.openers", move |_, params: UrisParams| {
            let o = o.clone();
            let associations =
                Associations::from_value(kernel.setting(ASSOCIATIONS_SETTING).as_ref());
            blocking(move || Ok(o.openers_for(&params.uris, &associations)))
        });
        ctx.method("os.paths", |_, params: UrisParams| async move {
            Ok(native_paths(&params.uris))
        });
        ctx.method("os.platform", |_, _: Value| {
            blocking(|| Ok(platform_info()))
        });

        let kernel = ctx.kernel();
        let mut changes = kernel.events().subscribe(vec!["registry.changed".into()]);
        ctx.spawn(async move {
            while changes.recv().await.is_some() {
                os.reload(&kernel.registry());
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
