use std::sync::Arc;

use atomo_kernel::{ActivationContext, Kernel, KernelResult, NativePlugin};
use atomo_types::Types;
use atomo_vfs::Vfs;

use crate::{
    specs_from, Config, ImageGenerator, OsGenerator, ThumbCancelParams, ThumbRequestParams,
    Thumbnails, ThumbsReadyEvent, DISK_MAX_SETTING, READY_EVENT,
};

pub struct ThumbnailsPlugin;

fn disk_max(kernel: &Kernel) -> u64 {
    kernel
        .setting(DISK_MAX_SETTING)
        .and_then(|v| v.as_u64())
        .unwrap_or(Config::default().disk_max_bytes)
}

impl NativePlugin for ThumbnailsPlugin {
    fn manifest(&self) -> &'static str {
        include_str!("../atomo-plugin.json")
    }

    fn activate(&self, ctx: &mut ActivationContext<'_>) -> KernelResult<()> {
        let vfs = ctx.service::<Vfs>()?;
        let types = ctx.service::<Types>()?;
        let kernel = ctx.kernel();
        let config = Config {
            disk_dir: ctx.cache_dir(),
            disk_max_bytes: disk_max(&kernel),
            ..Config::default()
        };
        let publisher = kernel.clone();
        let plugin_id = ctx.plugin_id().to_owned();
        let (thumbs, driver) = Thumbnails::new(vfs, types, config, move |items| {
            let payload = serde_json::to_value(ThumbsReadyEvent { items }).unwrap_or_default();
            let _ = publisher.publish(&plugin_id, READY_EVENT, payload);
        });
        thumbs.register(Arc::new(ImageGenerator));
        thumbs.register(Arc::new(OsGenerator::default()));
        thumbs.set_specs(specs_from(&kernel.registry()));
        ctx.provide(Arc::new(thumbs.clone()));
        ctx.spawn(driver);

        let t = thumbs.clone();
        ctx.method("thumbnails.request", move |_, p: ThumbRequestParams| {
            let t = t.clone();
            async move {
                Ok(t.request(
                    p.uris,
                    p.size,
                    p.scale.unwrap_or(1),
                    p.priority.unwrap_or(0),
                )
                .await)
            }
        });
        let t = thumbs.clone();
        ctx.method("thumbnails.cancel", move |_, p: ThumbCancelParams| {
            let n = t.cancel(&p.uris);
            async move { Ok(n) }
        });

        let mut changes = kernel
            .events()
            .subscribe(vec!["registry.changed".into(), "settings.changed".into()]);
        ctx.spawn(async move {
            while changes.recv().await.is_some() {
                thumbs.set_specs(specs_from(&kernel.registry()));
                thumbs.set_disk_max(disk_max(&kernel));
            }
        });
        Ok(())
    }
}
