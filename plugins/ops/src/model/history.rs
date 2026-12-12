//! What outlives a job: undo records, the activity log, interrupted jobs and
//! the internal clipboard.

use atomo_kernel::InvocationSource;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{Action, JobState, OpKind, OpStep};

/// One entry of the undo or redo stack, as listed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpUndoItem")]
pub struct UndoItem {
    #[ts(type = "number")]
    pub id: i64,
    pub description: String,
    #[ts(type = "number")]
    pub created_ms: i64,
    /// Part of the original job did not run (failed, cancelled, interrupted).
    pub partial: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpUndoStack")]
pub struct UndoStack {
    /// Most recent first.
    pub undo: Vec<UndoItem>,
    pub redo: Vec<UndoItem>,
}

/// An undo (or redo) record: the inverse steps, in execution order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UndoRecord {
    pub id: i64,
    pub description: String,
    pub job_id: String,
    pub steps: Vec<OpStep>,
    pub created_ms: i64,
    pub partial: bool,
}

/// One line of the activity log ("acme.sync moved 3 files in ~/Photos · Undo").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpActivityEntry")]
pub struct ActivityEntry {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub time_ms: i64,
    pub principal: String,
    pub source: InvocationSource,
    pub summary: String,
    pub kind: OpKind,
    pub job_id: String,
    pub state: JobState,
    #[ts(type = "number")]
    pub items: u64,
    pub undoable: bool,
}

/// A job found unfinished in the journal at startup (a crash).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpInterruptedJob")]
pub struct InterruptedJob {
    pub job_id: String,
    pub description: String,
    pub principal: String,
    #[ts(type = "number")]
    pub created_ms: i64,
    #[ts(type = "number")]
    pub done_steps: u64,
    /// Steps that were started but not confirmed: their effect may or may
    /// not have happened.
    pub pending: Vec<Action>,
    /// The undo record that rolls back the completed steps, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub undo_id: Option<i64>,
}

/// The internal clipboard (`atomo.ops.copy` / `cut` → `paste`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpsClipboardMode")]
pub enum ClipboardMode {
    Copy,
    Cut,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpsClipboard")]
pub struct Clipboard {
    pub mode: ClipboardMode,
    pub uris: Vec<String>,
    #[ts(type = "number")]
    pub time_ms: i64,
}
