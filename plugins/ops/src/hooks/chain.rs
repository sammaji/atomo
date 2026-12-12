//! The registered hooks, kept in execution order, and running them.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::RwLock;

use super::order::order;
use super::summary::{summarize, SummaryContext};
use super::{FailMode, HookDecision, HookPhase, HookSpec, OpHook};
use crate::model::{HookVeto, Plan};

#[derive(Clone)]
struct Registered {
    spec: HookSpec,
    hook: Arc<dyn OpHook>,
}

#[derive(Default)]
pub(crate) struct Hooks {
    /// Sorted in execution order.
    list: RwLock<Vec<Registered>>,
}

/// Outcome of the `willApply` chain.
pub(crate) struct ChainResult {
    pub notes: Vec<String>,
    pub veto: Option<HookVeto>,
}

impl Hooks {
    pub fn register(&self, spec: HookSpec, hook: Arc<dyn OpHook>) {
        let mut list = self.list.write();
        list.retain(|r| r.spec.id != spec.id);
        list.push(Registered { spec, hook });
        let specs: Vec<HookSpec> = list.iter().map(|r| r.spec.clone()).collect();
        let order = order(&specs);
        let mut by_id: BTreeMap<String, Registered> =
            list.drain(..).map(|r| (r.spec.id.clone(), r)).collect();
        *list = order.iter().filter_map(|id| by_id.remove(id)).collect();
    }

    pub fn unregister(&self, id: &str) -> bool {
        let mut list = self.list.write();
        let before = list.len();
        list.retain(|r| r.spec.id != id);
        list.len() != before
    }

    /// IDs in execution order.
    pub fn ids(&self) -> Vec<String> {
        self.list.read().iter().map(|r| r.spec.id.clone()).collect()
    }

    pub async fn will_apply(&self, plan: &Plan, ctx: &SummaryContext<'_>) -> ChainResult {
        let hooks = self.list.read().clone();
        let mut out = ChainResult {
            notes: Vec::new(),
            veto: None,
        };
        for r in hooks {
            if !r.spec.on.contains(&HookPhase::WillApply) {
                continue;
            }
            let Some(summary) = summarize(plan, &r.spec, ctx) else {
                continue;
            };
            if !r.spec.blocking {
                let hook = r.hook.clone();
                tokio::spawn(async move {
                    let _ = hook.will_apply(&summary).await;
                });
                continue;
            }
            let hook = r.hook.clone();
            let task = tokio::spawn(async move { hook.will_apply(&summary).await });
            let deadline = Duration::from_millis(r.spec.deadline_ms.max(1));
            let failure = match tokio::time::timeout(deadline, task).await {
                Ok(Ok(HookDecision::Allow)) => None,
                Ok(Ok(HookDecision::Annotate { notes })) => {
                    out.notes
                        .extend(notes.into_iter().map(|n| format!("{}: {n}", r.spec.id)));
                    None
                }
                Ok(Ok(HookDecision::Veto { reason })) => {
                    out.veto = Some(HookVeto {
                        hook: r.spec.id.clone(),
                        plugin: r.spec.plugin.clone(),
                        reason,
                    });
                    return out;
                }
                Ok(Err(_)) => Some("failed".to_owned()),
                Err(_) => Some(format!("timed out after {} ms", r.spec.deadline_ms)),
            };
            if let Some(what) = failure {
                match r.spec.on_timeout {
                    FailMode::FailClosed => {
                        out.veto = Some(HookVeto {
                            hook: r.spec.id.clone(),
                            plugin: r.spec.plugin.clone(),
                            reason: format!("the hook {what} (fail-closed)"),
                        });
                        return out;
                    }
                    FailMode::FailOpen => out
                        .notes
                        .push(format!("{}: {what}; ignored (fail-open)", r.spec.id)),
                }
            }
        }
        out
    }

    /// Fire `didApply` hooks, detached.
    pub fn did_apply(&self, plan: &Plan, ctx: &SummaryContext<'_>) {
        for r in self.list.read().iter() {
            if !r.spec.on.contains(&HookPhase::DidApply) {
                continue;
            }
            let Some(summary) = summarize(plan, &r.spec, ctx) else {
                continue;
            };
            let hook = r.hook.clone();
            let deadline = Duration::from_millis(r.spec.deadline_ms.max(1));
            tokio::spawn(async move {
                let _ = tokio::time::timeout(deadline, hook.did_apply(&summary)).await;
            });
        }
    }
}
