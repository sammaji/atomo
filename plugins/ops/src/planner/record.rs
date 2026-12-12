//! Planning an undo (or redo) record.

use atomo_kernel::KernelResult;

use super::builder::Builder;
use super::{is_within, PlanCtx};
use crate::model::{
    version_hex, Action, ConflictKind, ConflictPolicy, ItemInfo, OpConflict, OpKind, OpStep, Plan,
};

/// Plan an undo (or redo) record: re-check every precondition. An item that
/// changed since (`expectVersion`), vanished, or whose destination is taken
/// becomes a conflict (`skip`, or `replace` = proceed for changed items).
pub(crate) async fn plan_record(
    steps: &[OpStep],
    ctx: &PlanCtx<'_>,
    id: String,
    kind: OpKind,
    description: String,
) -> KernelResult<Plan> {
    let mut b = Builder::new(ctx);
    // Keys earlier steps of this record free (trash, move away…): a later
    // step may put something there (undo of a replace: trash, then restore).
    let mut freed: Vec<String> = Vec::new();
    for step in steps {
        b.check_cancel()?;
        let mut step = step.clone();
        if let (Some(expect), Some(subject)) = (step.expect_version.clone(), step.action.source()) {
            let subject = ctx.vfs.canonicalize(subject)?;
            let id = subject.to_string();
            let chosen = ctx.resolutions.get(&id);
            match b.stat_opt(&subject).await? {
                None => {
                    if chosen.is_none() {
                        b.conflicts.push(OpConflict {
                            id,
                            kind: ConflictKind::Missing,
                            source: None,
                            target: subject.to_string(),
                            source_info: None,
                            target_info: None,
                            allowed: vec![ConflictPolicy::Skip],
                        });
                    } else {
                        b.totals.skipped += 1;
                    }
                    continue;
                }
                Some(e) if version_hex(e.version) != expect || e.version == 0 => match chosen {
                    Some(ConflictPolicy::Replace) => {
                        step.expect_version = Some(version_hex(e.version))
                    }
                    Some(_) => {
                        b.totals.skipped += 1;
                        continue;
                    }
                    None => {
                        b.conflicts.push(OpConflict {
                            id,
                            kind: ConflictKind::Changed,
                            source: None,
                            target: subject.to_string(),
                            source_info: None,
                            target_info: Some(ItemInfo::from(&e)),
                            allowed: vec![ConflictPolicy::Skip, ConflictPolicy::Replace],
                        });
                        continue;
                    }
                },
                Some(_) => {}
            }
        }
        // Destinations must be free (a restore or move back never clobbers).
        let dest = match &step.action {
            Action::Move { to, .. } | Action::RestoreBackup { uri: to, .. } => Some(to.clone()),
            Action::Restore { record } => Some(record.original.clone()),
            Action::CreateDir { uri, .. } => Some(uri.clone()),
            _ => None,
        };
        if let Some(dest) = dest {
            let dest = ctx.vfs.canonicalize(&dest)?;
            let key = b.key(&dest)?;
            let was_freed = freed.iter().any(|f| is_within(&key, f));
            let existing = if was_freed {
                None
            } else {
                b.stat_opt(&dest).await?
            };
            if let Some(existing) = existing {
                if matches!(step.action, Action::CreateDir { scaffold: true, .. })
                    && existing.is_dir()
                {
                    continue; // the folder is already there
                }
                let id = dest.to_string();
                if ctx.resolutions.get(&id).is_some() {
                    b.totals.skipped += 1;
                } else {
                    b.conflicts.push(OpConflict {
                        id,
                        kind: ConflictKind::Exists,
                        source: step.action.source().map(str::to_owned),
                        target: dest.to_string(),
                        source_info: None,
                        target_info: Some(ItemInfo::from(&existing)),
                        allowed: vec![ConflictPolicy::Skip],
                    });
                }
                continue;
            }
        }
        if let Some(source) = step.action.source() {
            if !matches!(
                step.action,
                Action::RemoveDirIfEmpty { .. } | Action::Copy { .. }
            ) {
                freed.push(ctx.vfs.key(source)?);
            }
        }
        b.push(OpStep {
            replace: None,
            undo: true,
            ..step
        })?;
    }
    Ok(b.finish(id, kind, description))
}
