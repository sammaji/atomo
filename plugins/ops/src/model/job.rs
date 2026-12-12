//! Jobs: who started them, where they are, and what they report.

use atomo_kernel::{ErrorCode, InvocationSource};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{OpConflict, OpKind, Plan};

/// Who started a job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpOrigin")]
pub struct Origin {
    /// `user` or a plugin ID.
    pub principal: String,
    pub source: InvocationSource,
    /// A trusted user gesture from the shell; the circuit breaker pauses
    /// everything else that is mass-destructive.
    pub trusted_gesture: bool,
}

impl Origin {
    /// A trusted user gesture (menu, keybinding, palette, toolbar, pointer).
    pub fn user() -> Self {
        Origin {
            principal: "user".into(),
            source: InvocationSource::Menu,
            trusted_gesture: true,
        }
    }

    pub fn plugin(id: impl Into<String>) -> Self {
        Origin {
            principal: id.into(),
            source: InvocationSource::Plugin,
            trusted_gesture: false,
        }
    }
}

impl From<&atomo_kernel::Invocation> for Origin {
    fn from(inv: &atomo_kernel::Invocation) -> Self {
        Origin {
            principal: inv.caller.clone(),
            source: inv.source,
            trusted_gesture: inv.trusted_gesture,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpJobState")]
pub enum JobState {
    /// Expanding trees, detecting conflicts.
    Planning,
    /// Conflicts with policy `ask`: resolve with `ops.apply {planId, resolutions}`.
    NeedsResolution,
    /// Circuit breaker (or `ops.confirmTrash`): only `jobs.confirm` from the
    /// shell releases it.
    NeedsConfirmation,
    /// Waiting for a device/provider slot.
    Queued,
    Running,
    Paused,
    /// An item failed with error policy `ask`: `jobs.resolve`.
    WaitingForDecision,
    Completed,
    Failed,
    Cancelled,
}

impl JobState {
    pub fn is_finished(self) -> bool {
        matches!(
            self,
            JobState::Completed | JobState::Failed | JobState::Cancelled
        )
    }

    pub fn name(self) -> &'static str {
        match self {
            JobState::Planning => "planning",
            JobState::NeedsResolution => "needsResolution",
            JobState::NeedsConfirmation => "needsConfirmation",
            JobState::Queued => "queued",
            JobState::Running => "running",
            JobState::Paused => "paused",
            JobState::WaitingForDecision => "waitingForDecision",
            JobState::Completed => "completed",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpJobProgress")]
pub struct JobProgress {
    #[ts(type = "number")]
    pub items_done: u64,
    #[ts(type = "number")]
    pub items_total: u64,
    #[ts(type = "number")]
    pub bytes_done: u64,
    #[ts(type = "number")]
    pub bytes_total: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub current: Option<String>,
    /// Bytes per second (smoothed).
    #[ts(type = "number")]
    pub throughput: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub eta_ms: Option<u64>,
}

/// Why a job waits for `jobs.confirm`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpConfirmation")]
pub struct Confirmation {
    #[ts(type = "string")]
    pub reason: ConfirmationReason,
    pub message: String,
    #[ts(type = "number")]
    pub items: u64,
    #[ts(type = "number")]
    pub bytes: u64,
}

/// What asked for the confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConfirmationReason {
    /// A mass change not started by a user gesture.
    CircuitBreaker,
    /// The `ops.confirmTrash` setting.
    ConfirmTrash,
}

/// A hook vetoed the operation (the UI shows which hook, and why).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HookVeto {
    pub hook: String,
    pub plugin: String,
    pub reason: String,
}

/// A failed item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpItemError")]
pub struct ItemError {
    /// The step ID (`jobs.resolve {itemId}`).
    pub item_id: u32,
    pub uri: String,
    #[ts(type = "string")]
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpJobFailure")]
pub struct JobFailure {
    #[ts(type = "string")]
    pub code: ErrorCode,
    pub message: String,
}

/// A job snapshot (`jobs.get`, `jobs.list`, `ops.jobUpdated`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpJob")]
pub struct Job {
    pub id: String,
    pub kind: OpKind,
    pub description: String,
    pub state: JobState,
    pub origin: Origin,
    #[ts(type = "number")]
    pub created_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub finished_ms: Option<i64>,
    /// The current plan (resolve its conflicts with `ops.apply`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub plan_id: Option<String>,
    pub progress: JobProgress,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<OpConflict>>")]
    pub conflicts: Vec<OpConflict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub confirmation: Option<Confirmation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pending_error: Option<ItemError>,
    /// Items that failed and were skipped (capped at 100; see `errorCount`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<ItemError>>")]
    pub errors: Vec<ItemError>,
    #[ts(type = "number")]
    pub error_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub veto: Option<HookVeto>,
    /// Hook annotations (and fail-open notices).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub failure: Option<JobFailure>,
    /// Top-level results (the copies, the new folder…), for selection.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub created: Vec<String>,
    /// The undo record this job pushed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub undo_id: Option<i64>,
    pub undoable: bool,
}

/// What every `atomo.ops.*` command returns.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpCommandResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub job_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub state: Option<JobState>,
    /// The resulting URI of quick single-item operations (rename, new folder,
    /// new file), to select it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub uri: Option<String>,
    /// `{dryRun: true}`: the plan, nothing applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub plan: Option<Plan>,
    /// `atomo.ops.copy` / `cut`: how many URIs are on the clipboard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub count: Option<u32>,
}

/// Payload of `ops.completed` and `ops.failed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpJobFinishedEvent")]
pub struct JobFinishedEvent {
    pub job: Job,
}
