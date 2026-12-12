//! The `atomo.ops.*` commands. Their resources are the selection.

use atomo_kernel::{ActivationContext, Invocation, KernelError, KernelResult};
use serde_json::{json, Value};

use super::params::{Flags, NewArgs, RenameArgs, RenameManyArgs, TransferArgs};
use crate::engine::Ops;
use crate::model::{
    ClipboardMode, ConflictPolicy, JobState, OpCommandResult, OpKind, OpRequest, Origin,
    Resolutions,
};

fn first_resource(inv: &Invocation) -> KernelResult<String> {
    inv.resources
        .first()
        .cloned()
        .ok_or_else(|| KernelError::invalid_params("no item selected"))
}

fn need_resources(inv: &Invocation) -> KernelResult<()> {
    if inv.resources.is_empty() {
        Err(KernelError::invalid_params("no items selected"))
    } else {
        Ok(())
    }
}

/// Run (or dry-run) a request for a command. `quick` commands wait until the
/// job settles and return the resulting URI.
async fn run(
    ops: &Ops,
    request: OpRequest,
    origin: Origin,
    dry_run: bool,
    quick: bool,
) -> KernelResult<OpCommandResult> {
    if dry_run {
        return Ok(OpCommandResult {
            plan: Some(
                ops.plan_as(request, Resolutions::default(), &origin)
                    .await?,
            ),
            ..Default::default()
        });
    }
    let job_id = ops.submit(request, origin)?;
    finish(ops, job_id, quick).await
}

async fn finish(ops: &Ops, job_id: String, quick: bool) -> KernelResult<OpCommandResult> {
    let job = if quick {
        ops.settle(&job_id).await?
    } else {
        ops.job(&job_id)
            .ok_or_else(|| KernelError::internal(format!("job {job_id} disappeared")))?
    };
    if quick && job.state == JobState::Failed {
        if let Some(f) = job.failure {
            return Err(KernelError::new(f.code, f.message).with_data(json!({ "jobId": job_id })));
        }
    }
    Ok(OpCommandResult {
        uri: quick.then(|| job.created.first().cloned()).flatten(),
        state: Some(job.state),
        job_id: Some(job_id),
        ..Default::default()
    })
}

pub(super) fn register(ctx: &mut ActivationContext<'_>, ops: &Ops) -> KernelResult<()> {
    for (id, mode) in [
        ("atomo.ops.copy", ClipboardMode::Copy),
        ("atomo.ops.cut", ClipboardMode::Cut),
    ] {
        let o = ops.clone();
        ctx.command(id, move |inv: Invocation, _: Value| {
            let o = o.clone();
            async move {
                need_resources(&inv)?;
                let n = inv.resources.len() as u32;
                o.set_clipboard(mode, inv.resources)?;
                Ok(OpCommandResult {
                    count: Some(n),
                    ..Default::default()
                })
            }
        })?;
    }

    let o = ops.clone();
    ctx.command(
        "atomo.ops.paste",
        move |inv: Invocation, a: TransferArgs| {
            let o = o.clone();
            async move {
                let job = o.paste(&a.target, a.conflict, Origin::from(&inv))?;
                finish(&o, job, false).await
            }
        },
    )?;

    for (id, kind) in [
        ("atomo.ops.copyTo", OpKind::Copy),
        ("atomo.ops.moveTo", OpKind::Move),
    ] {
        let o = ops.clone();
        ctx.command(id, move |inv: Invocation, a: TransferArgs| {
            let o = o.clone();
            async move {
                need_resources(&inv)?;
                let origin = Origin::from(&inv);
                let request = OpRequest::new(kind, inv.resources, Some(a.target))
                    .conflict(a.conflict)
                    .on_error(a.on_error);
                run(&o, request, origin, a.dry_run, false).await
            }
        })?;
    }

    let o = ops.clone();
    ctx.command("atomo.ops.duplicate", move |inv: Invocation, a: Flags| {
        let o = o.clone();
        async move {
            need_resources(&inv)?;
            // Duplicates go next to each original: one copy job per folder.
            let mut by_parent: Vec<(String, Vec<String>)> = Vec::new();
            for r in &inv.resources {
                let url = o.vfs().canonicalize(r)?;
                let parent = atomo_vfs::uri::parent(&url)
                    .ok_or_else(|| KernelError::new("invalidTarget", "cannot duplicate a root"))?
                    .to_string();
                match by_parent.iter_mut().find(|(p, _)| *p == parent) {
                    Some((_, v)) => v.push(url.to_string()),
                    None => by_parent.push((parent, vec![url.to_string()])),
                }
            }
            let origin = Origin::from(&inv);
            let mut last = OpCommandResult::default();
            for (parent, sources) in by_parent {
                let request = OpRequest::new(OpKind::Copy, sources, Some(parent))
                    .conflict(ConflictPolicy::KeepBoth);
                last = run(
                    &o,
                    request,
                    origin.clone(),
                    a.dry_run,
                    inv.resources.len() == 1,
                )
                .await?;
            }
            Ok(last)
        }
    })?;

    let o = ops.clone();
    ctx.command("atomo.ops.rename", move |inv: Invocation, a: RenameArgs| {
        let o = o.clone();
        async move {
            let source = first_resource(&inv)?;
            let mut request =
                OpRequest::new(OpKind::Rename, vec![source], None).conflict(a.conflict);
            request.options.names = vec![a.new_name];
            run(&o, request, Origin::from(&inv), a.dry_run, true).await
        }
    })?;

    let o = ops.clone();
    ctx.command(
        "atomo.ops.renameMany",
        move |inv: Invocation, a: RenameManyArgs| {
            let o = o.clone();
            async move {
                let (sources, names) = a.renames.into_iter().map(|r| (r.uri, r.new_name)).unzip();
                let mut request =
                    OpRequest::new(OpKind::Rename, sources, None).conflict(a.conflict);
                request.options.names = names;
                run(&o, request, Origin::from(&inv), a.dry_run, false).await
            }
        },
    )?;

    for (id, kind) in [
        ("atomo.ops.newFolder", OpKind::CreateDir),
        ("atomo.ops.newFile", OpKind::CreateFile),
    ] {
        let o = ops.clone();
        ctx.command(id, move |inv: Invocation, a: NewArgs| {
            let o = o.clone();
            async move {
                let parent = match a.parent {
                    Some(p) => p,
                    None => first_resource(&inv)?,
                };
                let mut request = OpRequest::new(kind, vec![], Some(parent));
                request.options.names = a.name.into_iter().collect();
                request.options.template = a.template;
                request.options.content = a.content;
                run(&o, request, Origin::from(&inv), false, true).await
            }
        })?;
    }

    for (id, kind) in [
        ("atomo.ops.trash", OpKind::Trash),
        ("atomo.ops.deletePermanently", OpKind::DeletePermanently),
    ] {
        let o = ops.clone();
        ctx.command(id, move |inv: Invocation, a: Flags| {
            let o = o.clone();
            async move {
                need_resources(&inv)?;
                let mut request = OpRequest::new(kind, inv.resources.clone(), None);
                request.options.confirmed = a.confirmed;
                run(&o, request, Origin::from(&inv), a.dry_run, false).await
            }
        })?;
    }

    let o = ops.clone();
    ctx.command("atomo.ops.undo", move |inv: Invocation, _: Value| {
        let o = o.clone();
        async move {
            let job = o.undo(Origin::from(&inv))?;
            finish(&o, job, false).await
        }
    })?;
    let o = ops.clone();
    ctx.command("atomo.ops.redo", move |inv: Invocation, _: Value| {
        let o = o.clone();
        async move {
            let job = o.redo(Origin::from(&inv))?;
            finish(&o, job, false).await
        }
    })?;
    Ok(())
}
