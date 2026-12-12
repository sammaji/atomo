//! Operation hooks (`atomo.ops/hooks`, resolved as a chain).
//!
//! A hook is declared in a manifest (the [`HookSpec`]: which ops, selector,
//! deadline, failure mode, ordering) and implemented natively by an
//! [`OpHook`] registered with [`crate::Ops::register_hook`] under the
//! contribution's ID. Hooks see a [`PlanSummary`]: kinds, counts and the URIs
//! that matched their selector, never the plan itself.
//!
//! Order: `order` bucket (`pre` < `normal` < `post`), then `before`/`after`
//! constraints within the bucket, then ID. `willApply` hooks run in that order
//! and the first veto wins; a hook that misses its deadline (or panics)
//! vetoes when `fail-closed` (the default) and is ignored, with a note, when
//! `fail-open`. Non-blocking `willApply` hooks and all `didApply` hooks run
//! detached and cannot veto.

mod chain;
mod order;
mod summary;

use std::future::Future;
use std::pin::Pin;

use atomo_kernel::InvocationSource;
use atomo_types::Selector;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::model::OpKind;

pub(crate) use chain::Hooks;
pub(crate) use summary::{match_path, SummaryContext};

pub type HookFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The extension point hooks are contributed to.
pub const HOOKS_POINT: &str = "atomo.ops/hooks";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum HookPhase {
    WillApply,
    DidApply,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum HookOrder {
    Pre,
    #[default]
    Normal,
    Post,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, rename = "HookFailMode")]
pub enum FailMode {
    FailOpen,
    #[default]
    FailClosed,
}

fn default_true() -> bool {
    true
}

fn default_deadline() -> u64 {
    300
}

fn default_on() -> Vec<HookPhase> {
    vec![HookPhase::WillApply]
}

/// One `atomo.ops/hooks` contribution.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HookSpec {
    pub id: String,
    #[serde(default = "default_on")]
    pub on: Vec<HookPhase>,
    /// Operation kinds the hook cares about; empty: all.
    #[serde(default)]
    pub ops: Vec<OpKind>,
    /// Only plans touching a matching URI reach the hook; the summary lists
    /// the matches. Without a selector, every item matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub selector: Option<Selector>,
    #[serde(default = "default_true")]
    pub blocking: bool,
    #[serde(default = "default_deadline")]
    #[ts(type = "number")]
    pub deadline_ms: u64,
    #[serde(default)]
    pub on_timeout: FailMode,
    #[serde(default)]
    pub order: HookOrder,
    /// Hook IDs this one runs before / after (same order bucket).
    #[serde(default)]
    pub before: Vec<String>,
    #[serde(default)]
    pub after: Vec<String>,
    /// The contributing plugin (filled in from the registry).
    #[serde(default)]
    pub plugin: String,
}

impl HookSpec {
    pub fn new(id: impl Into<String>, plugin: impl Into<String>) -> Self {
        HookSpec {
            id: id.into(),
            on: default_on(),
            ops: Vec::new(),
            selector: None,
            blocking: true,
            deadline_ms: default_deadline(),
            on_timeout: FailMode::FailClosed,
            order: HookOrder::Normal,
            before: Vec::new(),
            after: Vec::new(),
            plugin: plugin.into(),
        }
    }
}

/// What a URI is to the operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "HookItemRole")]
pub enum ItemRole {
    /// Consumed: trashed, deleted, moved or renamed away, copied from.
    Source,
    /// Created.
    Target,
    /// An existing item a `replace` overwrites.
    Overwrite,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "HookSummaryItem")]
pub struct SummaryItem {
    pub uri: String,
    pub role: ItemRole,
    pub kind: OpKind,
}

/// What a hook sees: kinds, counts, matched URIs, who asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PlanSummary {
    pub job_id: String,
    pub plan_id: String,
    pub description: String,
    pub kinds: Vec<OpKind>,
    #[ts(type = "number")]
    pub items: u64,
    #[ts(type = "number")]
    pub bytes: u64,
    #[ts(type = "number")]
    pub destructive_items: u64,
    /// Items matching the hook's selector (capped at 10,000).
    pub matched: Vec<SummaryItem>,
    pub principal: String,
    pub source: InvocationSource,
    pub trusted_gesture: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "decision", rename_all = "camelCase")]
#[ts(export)]
pub enum HookDecision {
    Allow,
    Veto { reason: String },
    Annotate { notes: Vec<String> },
}

/// A native operation hook. Futures should be cheap; they are bounded by the
/// spec's `deadlineMs`.
pub trait OpHook: Send + Sync + 'static {
    fn will_apply<'a>(&'a self, summary: &'a PlanSummary) -> HookFuture<'a, HookDecision> {
        let _ = summary;
        Box::pin(async { HookDecision::Allow })
    }

    /// After the job finished (any outcome); fire and forget.
    fn did_apply<'a>(&'a self, summary: &'a PlanSummary) -> HookFuture<'a, ()> {
        let _ = summary;
        Box::pin(async {})
    }
}
