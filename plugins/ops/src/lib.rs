//! `atomo.ops`: file operations as data before effects. A request is planned,
//! checked by hooks, confirmed if needed, applied as a job, journaled, and
//! can be undone.
//!
//! Each applied step journals its inverse; the inverses form the undo record:
//!
//! | Kind | Inverse (undo) |
//! |---|---|
//! | copy | trash the copies (top-level items) |
//! | move / rename | move back (stream back across providers) |
//! | create-dir / create-file | trash it |
//! | trash | restore from the trash ([`TrashRef`] in the journal) |
//! | restore | trash again |
//! | replace (conflict) | trash the new item, then restore the old one from the trash, or from the backup store on providers without a trash |
//! | delete-permanently | none: not undoable (the command requires `confirmed: true`) |
//!
//! Undo refuses (as a conflict: `skip`, or `replace` = proceed) items whose
//! version changed since the operation, that vanished, or whose original
//! place is taken.
//!
//! Safety rails plugins cannot bypass: `trash` never falls back to deleting;
//! permanent delete needs `confirmed`; a job not started by a user gesture
//! that would trash, delete or overwrite more than the circuit-breaker limits
//! waits until the user confirms it in the shell; destructive requests are
//! rate-limited per plugin; protected folders are enforced by a built-in
//! hook; cancellation reaches provider calls; streamed writes are atomic.
//! Jobs of plugin principals act with the caller's grants (see [`access`]).

pub mod access;
mod backup;
pub mod engine;
pub mod hooks;
mod journal;
pub mod model;
pub mod planner;
mod plugin;
pub mod protect;
mod settings;

pub use engine::{Ops, OpsConfig};
pub use hooks::{
    FailMode, HookDecision, HookFuture, HookOrder, HookPhase, HookSpec, ItemRole, OpHook,
    PlanSummary, SummaryItem,
};
pub use model::{
    Action, ActivityEntry, Clipboard, ClipboardMode, ConflictKind, ConflictPolicy, ErrorDecision,
    ErrorPolicy, InterruptedJob, Job, JobState, OpCommandResult, OpConflict, OpKind, OpOptions,
    OpRequest, OpStep, Origin, Plan, ReplaceMode, Resolutions, Strategy, TrashRef, UndoStack,
};
pub use planner::Template;
pub use plugin::{
    ActivityParams, JobIdParams, JobsResolveParams, OpsApplyParams, OpsPlanParams, OpsPlugin,
};
pub use protect::PROTECTED_HOOK_ID;
pub use settings::{SettingsFn, PROTECTED_SETTING};

#[cfg(test)]
mod tests;
