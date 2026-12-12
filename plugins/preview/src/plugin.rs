//! The native plugin: provides [`Preview`] and the `preview.*` protocol methods.

use std::sync::Arc;
use std::time::Duration;

use atomo_kernel::{ActivationContext, KernelResult, NativePlugin};
use atomo_types::Types;
use atomo_vfs::Vfs;

use crate::{Preview, PreviewCloseParams, PreviewUriParams};

/// How often expired tokens are swept.
const SWEEP_INTERVAL: Duration = Duration::from_secs(60);

pub struct PreviewPlugin;

impl NativePlugin for PreviewPlugin {
    fn manifest(&self) -> &'static str {
        include_str!("../atomo-plugin.json")
    }

    fn activate(&self, ctx: &mut ActivationContext<'_>) -> KernelResult<()> {
        let vfs = ctx.service::<Vfs>()?;
        let types = ctx.service::<Types>()?;
        let preview = Arc::new(Preview::new(vfs, types));
        let kernel = ctx.kernel();
        preview.reload(&kernel.registry(), |k| kernel.setting(k));
        ctx.provide(preview.clone());

        let p = preview.clone();
        ctx.method("preview.open", move |_, params: PreviewUriParams| {
            let p = p.clone();
            async move { p.open(&params.uri).await }
        });
        let p = preview.clone();
        ctx.method("preview.close", move |_, params: PreviewCloseParams| {
            let closed = p.close(&params.token);
            async move { Ok(closed) }
        });
        let p = preview.clone();
        ctx.method("preview.resolve", move |_, params: PreviewUriParams| {
            let p = p.clone();
            async move { p.resolve(&params.uri).await }
        });

        let p = preview.clone();
        let mut changes = kernel
            .events()
            .subscribe(vec!["registry.changed".into(), "settings.changed".into()]);
        ctx.spawn(async move {
            while changes.recv().await.is_some() {
                p.reload(&kernel.registry(), |k| kernel.setting(k));
            }
        });
        ctx.spawn(async move {
            let mut tick = tokio::time::interval(SWEEP_INTERVAL);
            loop {
                tick.tick().await;
                preview.sweep();
            }
        });
        Ok(())
    }
}
