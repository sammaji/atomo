//! Parameters of the `ops.*` / `jobs.*` protocol methods (exported to
//! TypeScript) and arguments of the `atomo.ops.*` commands.

use atomo_kernel::InvocationSource;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::model::{ConflictPolicy, ErrorDecision, ErrorPolicy, OpRequest, Resolutions};

/// `ops.plan` params.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpsPlanParams {
    pub request: OpRequest,
    #[serde(default)]
    #[ts(optional)]
    pub resolutions: Option<Resolutions>,
}

/// `ops.apply` params.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpsApplyParams {
    pub plan_id: String,
    #[serde(default)]
    #[ts(optional)]
    pub resolutions: Option<Resolutions>,
    /// The gesture that applied it (default `menu`).
    #[serde(default)]
    #[ts(optional)]
    pub source: Option<InvocationSource>,
}

/// Params of the methods that act on one job.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct JobIdParams {
    pub job_id: String,
}

/// `jobs.resolve` params.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct JobsResolveParams {
    pub job_id: String,
    pub item_id: u32,
    pub decision: ErrorDecision,
    #[serde(default)]
    #[ts(optional)]
    pub apply_to_all: Option<bool>,
}

/// `ops.activity` params.
#[derive(Debug, Clone, Default, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpActivityParams")]
pub struct ActivityParams {
    #[serde(default)]
    #[ts(optional)]
    pub limit: Option<u32>,
}

/// `atomo.ops.paste`, `copyTo` and `moveTo` arguments.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct TransferArgs {
    pub target: String,
    pub conflict: ConflictPolicy,
    pub on_error: ErrorPolicy,
    pub dry_run: bool,
}

/// `atomo.ops.duplicate`, `trash` and `deletePermanently` arguments.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Flags {
    pub dry_run: bool,
    pub confirmed: bool,
}

/// `atomo.ops.rename` arguments (the item is the first resource).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RenameArgs {
    pub new_name: String,
    #[serde(default)]
    pub conflict: ConflictPolicy,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RenameItem {
    pub uri: String,
    pub new_name: String,
}

/// `atomo.ops.renameMany` arguments.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RenameManyArgs {
    pub renames: Vec<RenameItem>,
    #[serde(default)]
    pub conflict: ConflictPolicy,
    #[serde(default)]
    pub dry_run: bool,
}

/// `atomo.ops.newFolder` and `newFile` arguments.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct NewArgs {
    pub parent: Option<String>,
    pub name: Option<String>,
    pub template: Option<String>,
    pub content: Option<String>,
}
