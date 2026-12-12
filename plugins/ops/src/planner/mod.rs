//! The planner turns a request into a [`Plan`]: it expands trees, detects
//! conflicts, sums totals and picks transfer strategies. It only lists and
//! stats; it never changes the file system.
//!
//! Strategies: a move inside one provider is one atomic `rename` step (a
//! folder included); a copy inside one provider with `server-side-copy` is one
//! `serverCopy` step (folders recursive; the subtree is walked for totals).
//! Anything else streams: folders expand into `createDir` + one step per file
//! (+ `removeDirIfEmpty` of the source after a move), each file read in
//! chunks into an atomic writer. Folder conflicts that merge expand the same
//! way. Expansion is capped ([`STEP_CAP`] steps, [`WALK_CAP`] entries walked
//! for totals); a walk that hits the cap marks the plan `truncated`.

mod builder;
mod conflict;
mod describe;
mod record;
mod requests;
mod transfer;

use atomo_kernel::{KernelError, KernelResult};
use atomo_vfs::Vfs;
use tokio_util::sync::CancellationToken;

use crate::model::{OpKind, OpRequest, Plan, Resolutions};
use builder::Builder;

pub(crate) use describe::describe;
pub(crate) use record::plan_record;

/// Most steps a plan may expand to.
pub const STEP_CAP: usize = 200_000;
/// Most entries walked to compute totals (beyond: `truncated`).
pub const WALK_CAP: u64 = 1_000_000;

pub const DEFAULT_FOLDER_NAME: &str = "untitled folder";
pub const DEFAULT_FILE_NAME: &str = "untitled.txt";

/// A file template (`atomo.ops/templates`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    pub name: String,
    pub content: String,
}

pub(crate) type TemplateFn<'a> = &'a (dyn Fn(&str) -> Option<Template> + Send + Sync);
pub(crate) type ProgressFn<'a> = &'a (dyn Fn(u64) + Send + Sync);

pub(crate) struct PlanCtx<'a> {
    pub vfs: &'a Vfs,
    pub cancel: &'a CancellationToken,
    pub resolutions: &'a Resolutions,
    /// Items discovered so far (planning progress).
    pub progress: ProgressFn<'a>,
    pub templates: TemplateFn<'a>,
}

/// `key` (a VFS key) is strictly below the folder `dir`.
pub(crate) fn is_below(key: &str, dir: &str) -> bool {
    key.starts_with(&format!("{}/", dir.trim_end_matches('/')))
}

/// `key` is `dir` itself or below it.
pub(crate) fn is_within(key: &str, dir: &str) -> bool {
    key == dir || is_below(key, dir)
}

pub(crate) fn confirmation_required() -> KernelError {
    KernelError::new(
        "confirmationRequired",
        "deleting permanently cannot be undone; the request must be confirmed (`confirmed: true`)",
    )
}

/// Plan a request.
pub(crate) async fn plan(req: &OpRequest, ctx: &PlanCtx<'_>, id: String) -> KernelResult<Plan> {
    let mut b = Builder::new(ctx);
    let mut description = describe(req);
    match req.kind {
        OpKind::Copy | OpKind::Move => requests::transfer(&mut b, req).await?,
        OpKind::Rename => requests::rename(&mut b, req).await?,
        OpKind::CreateDir | OpKind::CreateFile => {
            if let Some(shown) = requests::create(&mut b, req).await? {
                description = shown;
            }
        }
        OpKind::Trash | OpKind::DeletePermanently => requests::remove(&mut b, req).await?,
        OpKind::Restore => requests::restore(&mut b, req).await?,
        OpKind::Undo | OpKind::Redo => {
            return Err(KernelError::invalid_params(
                "undo and redo are not operation requests; use the undo and redo commands",
            ))
        }
    }
    Ok(b.finish(id, req.kind, description))
}
