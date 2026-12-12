//! Applying a plan step by step.
//!
//! Each step is written to the journal as `pending` before its effect and
//! marked `done` with its inverse afterwards, so a crash in between leaves
//! evidence. A `replace` target is moved aside (trash or backup store) before
//! the effect and put back if the effect fails. Transient errors are retried;
//! other failures follow the job's error policy.

use std::collections::HashSet;
use std::time::Duration;

use atomo_kernel::{KernelError, KernelResult};
use atomo_vfs::uri;

use super::job::JobCell;
use super::{cancelled, is_cancelled, Engine};
use crate::model::{
    version_hex, Action, ErrorDecision, ErrorPolicy, ItemError, JobState, OpStep, Plan, ReplaceMode,
};
use crate::planner::is_below;

/// Retries of transient (`busy` / `unavailable`) errors per step.
const RETRIES: u32 = 3;
/// Most failed items listed on a job (the rest are only counted).
const ERRORS_KEPT: usize = 100;
/// Most created URIs reported on a job (for selecting the results).
const CREATED_KEPT: usize = 1000;

fn is_transient(e: &KernelError) -> bool {
    e.code == "busy" || e.code == "unavailable"
}

/// What applying a plan produced.
#[derive(Default)]
pub(super) struct Applied {
    /// Per executed step (plan order): its inverse steps.
    pub inverses: Vec<Vec<OpStep>>,
    /// IDs of the steps that ran.
    pub executed: HashSet<u32>,
    /// Top-level items created (not their children).
    pub created: Vec<String>,
    pub error: Option<KernelError>,
}

/// The outcome of one executed step.
struct Executed {
    /// What undoes it, in execution order.
    inverse: Vec<OpStep>,
    /// Its bytes were already counted while streaming.
    streamed: bool,
}

impl Engine {
    pub(super) async fn apply(&self, job: &JobCell, plan: &Plan, out: &mut Applied) {
        // Folders that failed: their children are skipped.
        let mut failed_dirs: Vec<String> = Vec::new();
        // Folders this job created: their children are not reported as
        // created on their own.
        let mut created_dirs: HashSet<String> = HashSet::new();
        for step in &plan.steps {
            if let Err(e) = self.checkpoint(job).await {
                out.error = Some(e);
                return;
            }
            let target_key = self.vfs.key(step.action.target()).unwrap_or_default();
            if failed_dirs.iter().any(|d| is_below(&target_key, d)) {
                job.update(|s| s.snap.progress.items_done += step.items);
                continue;
            }
            job.update(|s| s.snap.progress.current = Some(step.action.target().to_owned()));
            let seq = step.id as u64;
            loop {
                if let Err(e) = self.journal.step_pending(&job.id, seq, step) {
                    out.error = Some(e);
                    return;
                }
                match self.exec_with_retry(job, step).await {
                    Ok(executed) => {
                        let journaled: &[OpStep] = if step.undo { &executed.inverse } else { &[] };
                        let _ = self.journal.step_done(&job.id, seq, journaled);
                        out.executed.insert(step.id);
                        if step.undo && !executed.inverse.is_empty() {
                            out.inverses.push(executed.inverse);
                        }
                        if step.action.creates() {
                            let parent_created = uri::canonicalize(step.action.target())
                                .ok()
                                .and_then(|u| uri::parent(&u))
                                .and_then(|p| self.vfs.key(&p).ok())
                                .is_some_and(|k| created_dirs.contains(&k));
                            if step.is_dir {
                                created_dirs.insert(target_key.clone());
                            }
                            if !parent_created && out.created.len() < CREATED_KEPT {
                                out.created.push(step.action.target().to_owned());
                            }
                        }
                        job.update(|s| s.snap.progress.items_done += step.items);
                        if !executed.streamed {
                            job.add_bytes(step.bytes, true);
                        }
                        break;
                    }
                    Err(e) if is_cancelled(&e) => {
                        let _ = self.journal.step_failed(&job.id, seq);
                        out.error = Some(e);
                        return;
                    }
                    Err(e) => {
                        let _ = self.journal.step_failed(&job.id, seq);
                        let item = ItemError {
                            item_id: step.id,
                            uri: step.action.target().to_owned(),
                            code: e.code.clone(),
                            message: e.message.clone(),
                        };
                        let decision = match self.decide(job, &item).await {
                            Ok(d) => d,
                            Err(c) => {
                                out.error = Some(c);
                                return;
                            }
                        };
                        if decision == ErrorDecision::Retry {
                            continue;
                        }
                        job.update(|s| {
                            s.snap.error_count += 1;
                            if s.snap.errors.len() < ERRORS_KEPT {
                                s.snap.errors.push(item);
                            }
                            s.snap.progress.items_done += step.items;
                        });
                        if decision == ErrorDecision::Abort {
                            out.error = Some(e);
                            return;
                        }
                        if step.is_dir {
                            failed_dirs.push(target_key.clone());
                        }
                        break;
                    }
                }
            }
        }
        job.update(|s| s.snap.progress.current = None);
    }

    /// What to do about a failed item: the sticky decision, the job's
    /// policy, or (policy `ask`) wait for `jobs.resolve`.
    async fn decide(&self, job: &JobCell, item: &ItemError) -> KernelResult<ErrorDecision> {
        if let Some(d) = job.st.lock().sticky_decision {
            return Ok(d);
        }
        match job.error_policy {
            ErrorPolicy::Skip => Ok(ErrorDecision::Skip),
            ErrorPolicy::Abort => Ok(ErrorDecision::Abort),
            ErrorPolicy::Ask => {
                job.update(|s| {
                    s.snap.pending_error = Some(item.clone());
                    s.decision = None;
                });
                self.set_state(job, JobState::WaitingForDecision);
                job.wait_until(|s| s.decision.is_some()).await?;
                let d = job
                    .st
                    .lock()
                    .decision
                    .take()
                    .unwrap_or(ErrorDecision::Abort);
                job.update(|s| s.snap.pending_error = None);
                self.set_state(job, JobState::Running);
                Ok(d)
            }
        }
    }

    async fn exec_with_retry(&self, job: &JobCell, step: &OpStep) -> KernelResult<Executed> {
        let mut attempt = 0;
        loop {
            match self.exec(job, step).await {
                Err(e) if is_transient(&e) && attempt < RETRIES => {
                    let backoff = Duration::from_millis(50 * 4u64.pow(attempt));
                    attempt += 1;
                    tokio::select! {
                        _ = tokio::time::sleep(backoff) => {}
                        _ = job.cancel.cancelled() => return Err(cancelled()),
                    }
                }
                other => return other,
            }
        }
    }

    /// One step: check its precondition, move a replaced target aside, run
    /// the effect, and build the inverse steps.
    async fn exec(&self, job: &JobCell, step: &OpStep) -> KernelResult<Executed> {
        if let (Some(expect), Some(subject)) = (&step.expect_version, step.action.source()) {
            let e = self.vfs.stat(subject).await?;
            if &version_hex(e.version) != expect {
                return Err(KernelError::new(
                    "changed",
                    format!("{subject} changed since the operation"),
                ));
            }
        }
        let target = step.action.target().to_owned();
        let aside = match step.replace {
            None => None,
            Some(ReplaceMode::Trash) => Some(Action::Restore {
                record: self.vfs.trash(&target).await?.into(),
            }),
            Some(ReplaceMode::Backup) => {
                let max = self.settings.backup_store_max_bytes();
                let backup = self
                    .backups
                    .snapshot(&self.vfs, &target, max, &job.cancel)
                    .await?;
                Some(Action::RestoreBackup {
                    uri: target.clone(),
                    backup,
                })
            }
        };
        // With a backup the old file is still in place: overwrite it
        // atomically. With the trash it is already gone.
        let overwrite = step.replace == Some(ReplaceMode::Backup);
        match self.effect(job, &step.action, overwrite).await {
            Ok((mut inverse, streamed)) => {
                inverse.extend(aside);
                let inverse = inverse
                    .into_iter()
                    .map(|action| OpStep {
                        is_dir: step.is_dir,
                        bytes: step.bytes,
                        items: step.items,
                        ..OpStep::new(action)
                    })
                    .collect();
                Ok(Executed { inverse, streamed })
            }
            Err(e) => {
                if let Some(Action::Restore { record }) = aside {
                    if let Err(re) = self.vfs.restore(&(&record).into()).await {
                        return Err(KernelError::new(
                            e.code.clone(),
                            format!(
                                "{}; the replaced item could not be put back ({re}) and is in the Trash",
                                e.message
                            ),
                        ));
                    }
                }
                Err(e)
            }
        }
    }
}
