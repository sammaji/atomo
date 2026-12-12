//! Starting jobs and driving them up to the point where they apply: plan,
//! wait for resolutions, run the `willApply` hooks, wait for confirmation,
//! queue for a device slot.

use std::sync::Arc;

use atomo_kernel::{KernelError, KernelResult};
use tokio_util::sync::CancellationToken;

use super::apply::Applied;
use super::job::{JobCell, JobInput, NewJob};
use super::{cancelled, Engine};
use crate::access::{self, Guard};
use crate::hooks::SummaryContext;
use crate::journal::Stack;
use crate::model::{
    Confirmation, ConfirmationReason, ErrorPolicy, JobState, OpKind, OpRequest, Origin, Plan,
    Resolutions,
};
use crate::planner::{self, PlanCtx};

impl JobCell {
    pub(super) fn summary_context(&self) -> SummaryContext<'_> {
        SummaryContext {
            job_id: &self.id,
            job_kind: self.kind,
            principal: &self.origin.principal,
            source: self.origin.source,
            trusted_gesture: self.origin.trusted_gesture,
        }
    }
}

impl Engine {
    pub(super) fn submit(
        self: Arc<Self>,
        request: OpRequest,
        origin: Origin,
        resolutions: Resolutions,
        clear_clipboard: bool,
    ) -> KernelResult<String> {
        if matches!(request.kind, OpKind::Undo | OpKind::Redo) {
            return Err(KernelError::invalid_params(
                "undo and redo are not operation requests; use the undo and redo commands",
            ));
        }
        if request.kind == OpKind::DeletePermanently && !request.options.confirmed {
            return Err(planner::confirmation_required());
        }
        self.rate.check(&origin, request.kind)?;
        // A restricted principal's job is admitted now, while the grants of
        // the invocation that started it are alive, and keeps them until it
        // ends.
        let id = self.next_id("j");
        let scope = self.scope_for(&origin);
        let guard = match &scope {
            Some(s) => Some(s.admit(&id, &access::request_items(&request))?),
            None => None,
        };
        let job = self.new_job(NewJob {
            id,
            scope,
            kind: request.kind,
            description: planner::describe(&request),
            origin,
            error_policy: request.options.on_error,
            input: JobInput::Request(request),
            resolutions,
            clear_clipboard,
        });
        let id = job.id.clone();
        self.spawn(job, guard);
        Ok(id)
    }

    pub(super) fn run_record(
        self: Arc<Self>,
        stack: Stack,
        origin: Origin,
    ) -> KernelResult<String> {
        let record = self.journal.pop(stack)?.ok_or_else(|| match stack {
            Stack::Undo => KernelError::new("nothingToUndo", "there is nothing to undo"),
            Stack::Redo => KernelError::new("nothingToRedo", "there is nothing to redo"),
        })?;
        self.undo_changed();
        let (kind, verb) = match stack {
            Stack::Undo => (OpKind::Undo, "Undo"),
            Stack::Redo => (OpKind::Redo, "Redo"),
        };
        let job = self.new_job(NewJob {
            id: self.next_id("j"),
            scope: self.scope_for(&origin),
            kind,
            description: format!("{verb} {}", record.description),
            origin,
            input: JobInput::Record {
                record,
                redo: stack == Stack::Redo,
            },
            error_policy: ErrorPolicy::Ask,
            resolutions: Resolutions::default(),
            clear_clipboard: false,
        });
        let id = job.id.clone();
        self.spawn(job, None);
        Ok(id)
    }

    /// Run the job; a restricted principal's job runs confined, and its
    /// retained grants (`guard`) end with it.
    fn spawn(self: Arc<Self>, job: Arc<JobCell>, guard: Option<Guard>) {
        let rt = self.rt.clone();
        rt.spawn(async move {
            let _guard = guard;
            let run = async {
                let (plan, applied) = self.drive(&job).await;
                self.finish(&job, plan, applied).await;
            };
            match job.scope.clone() {
                Some(scope) => scope.confine(Box::pin(run)).await,
                None => run.await,
            }
        });
    }

    pub(super) async fn make_plan(
        &self,
        request: &OpRequest,
        resolutions: &Resolutions,
        cancel: &CancellationToken,
        id: String,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> KernelResult<Plan> {
        let templates = |id: &str| self.templates.read().get(id).cloned();
        let ctx = PlanCtx {
            vfs: &self.vfs,
            cancel,
            resolutions,
            progress,
            templates: &templates,
        };
        planner::plan(request, &ctx, id).await
    }

    async fn plan_job(&self, job: &JobCell) -> KernelResult<Plan> {
        let resolutions = job.st.lock().resolutions.clone();
        let id = self.next_id("p");
        let progress = |n: u64| job.update(|s| s.snap.progress.items_total = n);
        match &job.input {
            JobInput::Request(r) => {
                self.make_plan(r, &resolutions, &job.cancel, id, &progress)
                    .await
            }
            JobInput::Record { record, .. } => {
                let ctx = PlanCtx {
                    vfs: &self.vfs,
                    cancel: &job.cancel,
                    resolutions: &resolutions,
                    progress: &progress,
                    templates: &|_| None,
                };
                let description = job.snapshot().description;
                planner::plan_record(&record.steps, &ctx, id, job.kind, description).await
            }
        }
    }

    /// Plan → resolve → hooks → confirm → queue → apply. Returns the plan
    /// (if planning succeeded) and what was applied.
    async fn drive(&self, job: &JobCell) -> (Option<Plan>, Applied) {
        let mut applied = Applied::default();
        // Until the job has begun, `finish` has no use for the plan.
        let plan = match self.plan_until_resolved(job).await {
            Ok(plan) => plan,
            Err(e) => {
                applied.error = Some(e);
                return (None, applied);
            }
        };
        if let Err(e) = self.prepare(job, &plan).await {
            applied.error = Some(e);
            return (Some(plan), applied);
        }
        if plan.steps.is_empty() {
            return (Some(plan), applied);
        }
        let _permits = tokio::select! {
            p = self.acquire_slots(&plan) => p,
            _ = job.cancel.cancelled() => {
                applied.error = Some(cancelled());
                return (Some(plan), applied);
            }
        };
        if let Err(e) = self.journal.begin_job(
            &job.id,
            job.kind,
            &job.snapshot().description,
            &job.origin.principal,
            job.origin.source,
        ) {
            applied.error = Some(e);
            return (Some(plan), applied);
        }
        job.update(|s| s.began = true);
        self.set_state(job, JobState::Running);
        self.apply(job, &plan, &mut applied).await;
        (Some(plan), applied)
    }

    /// Plan, and re-plan each time new resolutions arrive, until the plan has
    /// no conflicts left.
    async fn plan_until_resolved(&self, job: &JobCell) -> KernelResult<Plan> {
        loop {
            self.set_state(job, JobState::Planning);
            let plan = self.plan_job(job).await?;
            if plan.conflicts.is_empty() {
                return Ok(plan);
            }
            job.update(|s| {
                s.snap.conflicts = plan.conflicts.clone();
                s.snap.plan_id = Some(plan.id.clone());
                s.resolved = false;
            });
            self.set_state(job, JobState::NeedsResolution);
            job.wait_until(|s| s.resolved).await?;
        }
    }

    /// Publish the plan on the job, then check scope, run the hooks, wait
    /// for confirmation and queue. A plan without steps returns right after
    /// publishing.
    async fn prepare(&self, job: &JobCell, plan: &Plan) -> KernelResult<()> {
        job.update(|s| {
            if matches!(job.input, JobInput::Request(_)) {
                s.snap.description = plan.description.clone();
            }
            s.snap.conflicts.clear();
            s.snap.plan_id = Some(plan.id.clone());
            s.snap.undoable = plan.undoable;
            s.snap.progress.items_total = plan.totals.items;
            s.snap.progress.bytes_total = plan.totals.bytes;
        });
        if plan.steps.is_empty() {
            return Ok(());
        }
        // Admission only covered the top-level items: check every expanded
        // step too, so a recursive copy cannot reach a denied child.
        if let Some(scope) = &job.scope {
            scope.check(access::plan_items(plan)).await?;
        }

        let chain = self.hooks.will_apply(plan, &job.summary_context()).await;
        job.update(|s| s.snap.notes.extend(chain.notes));
        if let Some(veto) = chain.veto {
            let message = format!(
                "blocked by the hook {} of {}: {}",
                veto.hook, veto.plugin, veto.reason
            );
            job.update(|s| s.snap.veto = Some(veto.clone()));
            return Err(KernelError::new("vetoed", message)
                .with_data(serde_json::to_value(&veto).unwrap_or_default()));
        }

        if let Some(confirmation) = self.confirmation(job, plan) {
            job.update(|s| s.snap.confirmation = Some(confirmation));
            self.set_state(job, JobState::NeedsConfirmation);
            job.wait_until(|s| s.confirmed).await?;
            job.update(|s| s.snap.confirmation = None);
        }
        self.set_state(job, JobState::Queued);
        Ok(())
    }

    /// Whether the job must wait for the user: the circuit breaker stops
    /// mass changes that no user gesture started, and `ops.confirmTrash`
    /// asks before trashing.
    fn confirmation(&self, job: &JobCell, plan: &Plan) -> Option<Confirmation> {
        let d = &plan.destructive;
        if !job.origin.trusted_gesture && (d.items > 0 || d.permanent) {
            let (max_items, max_bytes) = self.settings.circuit_breaker();
            if d.items > max_items || d.bytes > max_bytes || plan.truncated {
                return Some(Confirmation {
                    reason: ConfirmationReason::CircuitBreaker,
                    message: format!(
                        "{} would remove or overwrite {}{} items ({} bytes); confirm to continue",
                        job.origin.principal,
                        d.items,
                        if plan.truncated { " or more" } else { "" },
                        d.bytes,
                    ),
                    items: d.items,
                    bytes: d.bytes,
                });
            }
        }
        let confirmed = matches!(&job.input, JobInput::Request(r) if r.options.confirmed);
        if job.kind == OpKind::Trash && !confirmed && self.settings.confirm_trash() {
            return Some(Confirmation {
                reason: ConfirmationReason::ConfirmTrash,
                message: format!("Move {} items to the Trash?", d.items),
                items: d.items,
                bytes: d.bytes,
            });
        }
        None
    }

    /// Pause point between steps and chunks: honors cancel and pause.
    pub(super) async fn checkpoint(&self, job: &JobCell) -> KernelResult<()> {
        if job.cancel.is_cancelled() {
            return Err(cancelled());
        }
        if job.st.lock().paused {
            self.set_state(job, JobState::Paused);
            job.wait_until(|s| !s.paused).await?;
            self.set_state(job, JobState::Running);
        }
        Ok(())
    }
}
