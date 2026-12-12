//! What a hook sees of a plan: the items it touches that match the hook's
//! ops and selector.

use std::collections::BTreeSet;

use atomo_kernel::InvocationSource;
use atomo_types::{ResourceInfo, Selector};
use atomo_vfs::uri;

use super::{HookSpec, ItemRole, PlanSummary, SummaryItem};
use crate::model::{Action, OpKind, Plan};

/// Summary items are capped (a 1M-file copy does not hand hooks 1M URIs).
const SUMMARY_CAP: usize = 10_000;

pub(crate) struct SummaryContext<'a> {
    pub job_id: &'a str,
    pub job_kind: OpKind,
    pub principal: &'a str,
    pub source: InvocationSource,
    pub trusted_gesture: bool,
}

/// Every URI a plan touches, with its role and kind.
fn plan_items(plan: &Plan, job_kind: OpKind) -> Vec<(SummaryItem, bool)> {
    let mut out = Vec::new();
    let kind_of = |a: &Action| match (a, job_kind) {
        (Action::Move { .. }, OpKind::Rename) => OpKind::Rename,
        _ => a.kind(),
    };
    for step in &plan.steps {
        let kind = kind_of(&step.action);
        let mut push = |uri: &str, role| {
            out.push((
                SummaryItem {
                    uri: uri.to_owned(),
                    role,
                    kind,
                },
                step.is_dir,
            ))
        };
        match &step.action {
            Action::Copy { from, to, .. } | Action::Move { from, to, .. } => {
                push(from, ItemRole::Source);
                push(to, ItemRole::Target);
            }
            Action::Trash { uri }
            | Action::Delete { uri, .. }
            | Action::RemoveDirIfEmpty { uri } => push(uri, ItemRole::Source),
            Action::CreateDir { uri, .. }
            | Action::CreateFile { uri, .. }
            | Action::RestoreBackup { uri, .. } => push(uri, ItemRole::Target),
            Action::Restore { record } => push(&record.original, ItemRole::Target),
        }
        if step.replace.is_some() {
            push(step.action.target(), ItemRole::Overwrite);
        }
    }
    out
}

/// The kinds a plan involves (the job's kind plus its steps').
fn plan_kinds(plan: &Plan, job_kind: OpKind) -> Vec<OpKind> {
    let mut kinds: BTreeSet<OpKind> = plan_items(plan, job_kind)
        .into_iter()
        .map(|(i, _)| i.kind)
        .collect();
    if !matches!(job_kind, OpKind::Undo | OpKind::Redo) {
        kinds.insert(job_kind);
    }
    kinds.into_iter().collect()
}

/// The summary for one hook, or `None` if the hook does not apply.
pub(super) fn summarize(
    plan: &Plan,
    spec: &HookSpec,
    ctx: &SummaryContext<'_>,
) -> Option<PlanSummary> {
    let kinds = plan_kinds(plan, ctx.job_kind);
    if !spec.ops.is_empty() && !spec.ops.iter().any(|k| kinds.contains(k)) {
        return None;
    }
    let mut matched = Vec::new();
    let mut any = false;
    for (item, is_dir) in plan_items(plan, ctx.job_kind) {
        if !spec.ops.is_empty() && !spec.ops.contains(&item.kind) {
            continue;
        }
        if let Some(sel) = &spec.selector {
            if !selector_matches(sel, &item.uri, is_dir) {
                continue;
            }
        }
        any = true;
        if matched.len() < SUMMARY_CAP {
            matched.push(item);
        }
    }
    if spec.selector.is_some() && !any {
        return None;
    }
    Some(PlanSummary {
        job_id: ctx.job_id.to_owned(),
        plan_id: plan.id.clone(),
        description: plan.description.clone(),
        kinds,
        items: plan.totals.items,
        bytes: plan.totals.bytes,
        destructive_items: plan.destructive.items,
        matched,
        principal: ctx.principal.to_owned(),
        source: ctx.source,
        trusted_gesture: ctx.trusted_gesture,
    })
}

/// The decoded path used for globs: a filesystem path for `file:`, the
/// URI path otherwise.
pub(crate) fn match_path(url: &url::Url) -> String {
    if url.scheme() == "file" {
        if let Ok(p) = url.to_file_path() {
            return p.to_string_lossy().replace('\\', "/");
        }
    }
    percent_encoding::percent_decode_str(url.path())
        .decode_utf8_lossy()
        .into_owned()
}

fn selector_matches(sel: &Selector, uri_str: &str, is_dir: bool) -> bool {
    let Ok(url) = uri::canonicalize(uri_str) else {
        return false;
    };
    let name = uri::file_name(&url).unwrap_or_default();
    let path = match_path(&url);
    let kind = if is_dir {
        atomo_protocol::EntryKind::Directory
    } else {
        atomo_protocol::EntryKind::File
    };
    sel.matches(
        &ResourceInfo::new(&name, kind)
            .scheme(url.scheme())
            .path(&path),
    )
}
