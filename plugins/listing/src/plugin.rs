//! The native plugin: provides [`Listings`] and the `listing.*` protocol methods.

use std::sync::Arc;

use atomo_kernel::{ActivationContext, KernelError, KernelResult, NativePlugin};
use atomo_protocol::{
    CloseParams, EntryAtParams, FindParams, IndexOfParams, OpenParams, SetSpecParams,
};
use atomo_vfs::Vfs;

use crate::{Collation, Listings};

pub struct ListingPlugin;

impl NativePlugin for ListingPlugin {
    fn manifest(&self) -> &'static str {
        include_str!("../atomo-plugin.json")
    }

    fn activate(&self, ctx: &mut ActivationContext<'_>) -> KernelResult<()> {
        let listings = Arc::new(Listings::new(
            ctx.service::<Vfs>()?,
            Collation::from_env(),
            ctx.runtime().clone(),
        ));
        ctx.provide(listings.clone());

        let l = listings.clone();
        ctx.method("listing.open", move |call, params: OpenParams| {
            let l = l.clone();
            async move {
                let sink = call.sink.ok_or_else(|| {
                    KernelError::invalid_params("listing.open needs a subscription channel")
                })?;
                l.open(params, sink)
            }
        });
        let l = listings.clone();
        ctx.method("listing.setSpec", move |_, params: SetSpecParams| {
            let l = l.clone();
            async move { l.set_spec(params).await }
        });
        let l = listings.clone();
        ctx.method("listing.find", move |_, params: FindParams| {
            let l = l.clone();
            async move { l.find(params).await }
        });
        let l = listings.clone();
        ctx.method("listing.indexOf", move |_, params: IndexOfParams| {
            let l = l.clone();
            async move { l.index_of(params).await }
        });
        let l = listings.clone();
        ctx.method("listing.entry", move |_, params: EntryAtParams| {
            let l = l.clone();
            async move { l.entry_at(params) }
        });
        let l = listings;
        ctx.method("listing.close", move |_, params: CloseParams| {
            let l = l.clone();
            async move { l.close(params) }
        });
        Ok(())
    }
}
