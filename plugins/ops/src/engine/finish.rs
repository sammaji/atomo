//! Ending a job: push its undo (or redo) record, log the activity, publish
//! the final snapshot and fire the `didApply` hooks.

use std::collections::HashSet;

use super::apply::Applied;
use super::job::{JobCell, JobInput};
use super::{is_cancelled, Engine};
use crate::journal::{now_ms, Stack};
use crate::model::{
    version_hex, Action, ActivityEntry, JobFailure, JobFinishedEvent, JobState, OpStep, Plan,
    UndoRecord,
};

impl Engine {
    pub(super) async fn finish(&self, job: &JobCell, plan: Option<Plan>, applied: Applied) {
        let began = job.st.lock().began;
        let state = match &applied.error {
            None => JobState::Completed,
            Some(e) if is_cancelled(e) => JobState::Cancelled,
            Some(_) => JobState::Failed,
        };

        // The inverses, last step first.
        let mut inverse: Vec<OpStep> = applied.inverses.into_iter().rev().flatten().collect();
        self.seal(&mut inverse).await;
        for (i, s) in inverse.iter_mut().enumerate() {
            s.id = i as u32;
        }
        let description = job.snapshot().description;
        let undo_id = match &job.input {
            JobInput::Request(_) => {
                self.push_undo(job, &description, inverse, state != JobState::Completed)
            }
            JobInput::Record { .. } => {
                self.rotate_record(job, inverse, state, plan.as_ref(), &applied.executed)
            }
        };

        if began {
            let _ = self.journal.finish_job(&job.id, state, undo_id);
            let _ = self.journal.append_activity(&ActivityEntry {
                id: 0,
                time_ms: now_ms(),
                principal: job.origin.principal.clone(),
                source: job.origin.source,
                summary: match state {
                    JobState::Completed => description.clone(),
                    JobState::Cancelled => format!("{description} (cancelled)"),
                    _ => format!("{description} (failed)"),
                },
                kind: job.kind,
                job_id: job.id.clone(),
                state,
                items: applied.executed.len() as u64,
                undoable: undo_id.is_some(),
            });
        }
        if job.clear_clipboard && state == JobState::Completed {
            self.set_clipboard(None);
        }
        job.update(|s| {
            s.snap.state = state;
            s.snap.finished_ms = Some(now_ms());
            s.snap.failure = applied.error.as_ref().map(|e| JobFailure {
                code: e.code.clone(),
                message: e.message.clone(),
            });
            s.snap.created = applied.created;
            s.snap.undo_id = undo_id;
            s.snap.undoable = undo_id.is_some();
            s.snap.pending_error = None;
            s.snap.progress.current = None;
            s.snap.progress.eta_ms = None;
        });
        job.states.send_replace(state);
        self.flush(job, true);
        let topic = if state == JobState::Completed {
            "ops.completed"
        } else {
            "ops.failed"
        };
        self.publish(
            topic,
            JobFinishedEvent {
                job: job.snapshot(),
            },
        );
        if began {
            if let Some(plan) = &plan {
                self.hooks.did_apply(plan, &job.summary_context());
            }
        }
        job.done.send_replace(true);
    }

    /// Record the version of the item each inverse step consumes, so undo can
    /// refuse items that changed since.
    async fn seal(&self, steps: &mut [OpStep]) {
        for s in steps {
            if matches!(s.action, Action::RemoveDirIfEmpty { .. }) {
                continue;
            }
            if let Some(subject) = s.action.source() {
                if let Ok(e) = self.vfs.stat(subject).await {
                    s.expect_version = Some(version_hex(e.version));
                }
            }
        }
    }

    /// A request finished: push its inverse as a new undo record, which
    /// clears the redo stack. Returns the record's ID.
    fn push_undo(
        &self,
        job: &JobCell,
        description: &str,
        inverse: Vec<OpStep>,
        partial: bool,
    ) -> Option<i64> {
        if inverse.is_empty() {
            return None;
        }
        let record = UndoRecord {
            id: 0,
            description: description.to_owned(),
            job_id: job.id.clone(),
            steps: inverse,
            created_ms: now_ms(),
            partial,
        };
        let undo_id = self.journal.push(Stack::Undo, &record).ok();
        let _ = self.journal.clear(Stack::Redo);
        let _ = self.journal.prune(Stack::Undo, self.settings.undo_limit());
        self.undo_changed();
        undo_id
    }

    /// An undo (or redo) finished: its inverse goes onto the other stack, and
    /// whatever did not run goes back onto its own. Returns the ID of the
    /// record pushed onto the other stack.
    fn rotate_record(
        &self,
        job: &JobCell,
        inverse: Vec<OpStep>,
        state: JobState,
        plan: Option<&Plan>,
        executed: &HashSet<u32>,
    ) -> Option<i64> {
        let JobInput::Record { record, redo } = &job.input else {
            return None;
        };
        let (here, there) = if *redo {
            (Stack::Redo, Stack::Undo)
        } else {
            (Stack::Undo, Stack::Redo)
        };
        let partial = state != JobState::Completed;
        let undo_id = if inverse.is_empty() {
            None
        } else {
            self.journal
                .push(
                    there,
                    &UndoRecord {
                        id: 0,
                        description: record.description.clone(),
                        job_id: job.id.clone(),
                        steps: inverse,
                        created_ms: now_ms(),
                        partial: partial || record.partial,
                    },
                )
                .ok()
        };
        let remaining: Vec<OpStep> = if executed.is_empty() {
            // Nothing ran: put the record back as it was, unless the job
            // completed (the user skipped every item).
            if state == JobState::Completed {
                Vec::new()
            } else {
                record.steps.clone()
            }
        } else {
            plan.map(|p| {
                p.steps
                    .iter()
                    .filter(|s| !executed.contains(&s.id))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
        };
        if !remaining.is_empty() {
            let _ = self.journal.push(
                here,
                &UndoRecord {
                    partial: record.partial || !executed.is_empty(),
                    steps: remaining,
                    ..record.clone()
                },
            );
        }
        self.undo_changed();
        undo_id
    }
}
