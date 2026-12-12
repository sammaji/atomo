//! The `ops.*` and `jobs.*` protocol methods.

use atomo_kernel::{
    ActivationContext, CallContext, Caller, InvocationSource, KernelError, KernelResult,
};
use serde_json::Value;

use super::params::{
    ActivityParams, JobIdParams, JobsResolveParams, OpsApplyParams, OpsPlanParams,
};
use crate::engine::Ops;
use crate::model::Origin;

fn is_gesture(s: InvocationSource) -> bool {
    matches!(
        s,
        InvocationSource::Menu
            | InvocationSource::Keybinding
            | InvocationSource::Palette
            | InvocationSource::Toolbar
            | InvocationSource::Pointer
    )
}

/// Who is calling a protocol method: the shell is the user (trusted when the
/// source is a gesture); a plugin never is.
fn call_origin(call: &CallContext, source: Option<InvocationSource>) -> Origin {
    match call.caller {
        Caller::Shell => {
            let source = source.unwrap_or(InvocationSource::Menu);
            Origin {
                principal: "user".into(),
                source,
                trusted_gesture: is_gesture(source),
            }
        }
        // A plugin half behind a bridge: its own principal, never a gesture.
        Caller::Plugin(ref id) => Origin::plugin(id.clone()),
    }
}

pub(super) fn register(ctx: &mut ActivationContext<'_>, ops: &Ops) {
    let o = ops.clone();
    ctx.method("ops.plan", move |_, p: OpsPlanParams| {
        let o = o.clone();
        async move { o.plan(p.request, p.resolutions.unwrap_or_default()).await }
    });

    let o = ops.clone();
    ctx.method("ops.apply", move |call, p: OpsApplyParams| {
        let o = o.clone();
        async move {
            let job_id = o.apply(
                &p.plan_id,
                p.resolutions.unwrap_or_default(),
                call_origin(&call, p.source),
            )?;
            Ok(JobIdParams { job_id })
        }
    });

    let o = ops.clone();
    ctx.method("jobs.list", move |_, _: Value| {
        let o = o.clone();
        async move { Ok(o.jobs()) }
    });

    let o = ops.clone();
    ctx.method("jobs.get", move |_, p: JobIdParams| {
        let o = o.clone();
        async move {
            o.job(&p.job_id)
                .ok_or_else(|| KernelError::not_found(format!("no job {}", p.job_id)))
        }
    });

    type Control = fn(&Ops, &str) -> KernelResult<()>;
    let controls: [(&str, Control); 3] = [
        ("jobs.pause", Ops::pause),
        ("jobs.resume", Ops::resume),
        ("jobs.cancel", Ops::cancel),
    ];
    for (name, f) in controls {
        let o = ops.clone();
        ctx.method(name, move |_, p: JobIdParams| {
            let o = o.clone();
            async move { f(&o, &p.job_id) }
        });
    }

    let o = ops.clone();
    ctx.method("jobs.confirm", move |call, p: JobIdParams| {
        let o = o.clone();
        async move {
            if call.caller != Caller::Shell {
                return Err(KernelError::new(
                    "forbidden",
                    "only the shell can confirm an operation",
                ));
            }
            o.confirm(&p.job_id, &Origin::user())
        }
    });

    let o = ops.clone();
    ctx.method("jobs.resolve", move |_, p: JobsResolveParams| {
        let o = o.clone();
        async move {
            o.resolve(
                &p.job_id,
                p.item_id,
                p.decision,
                p.apply_to_all.unwrap_or(false),
            )
        }
    });

    let o = ops.clone();
    ctx.method("ops.undoStack", move |_, _: Value| {
        let o = o.clone();
        async move { o.undo_stack() }
    });

    let o = ops.clone();
    ctx.method("ops.activity", move |_, p: ActivityParams| {
        let o = o.clone();
        async move { o.activity(p.limit.unwrap_or(100).min(10_000)) }
    });

    let o = ops.clone();
    ctx.method("ops.clipboard", move |_, _: Value| {
        let o = o.clone();
        async move { Ok(o.clipboard()) }
    });

    let o = ops.clone();
    ctx.method("ops.interrupted", move |_, _: Value| {
        let o = o.clone();
        async move { o.interrupted() }
    });

    let o = ops.clone();
    ctx.method("ops.dismissInterrupted", move |_, p: JobIdParams| {
        let o = o.clone();
        async move { o.dismiss_interrupted(&p.job_id) }
    });
}
