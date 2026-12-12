//! `journal.db`: the write-ahead operations journal, the undo/redo stacks,
//! the activity log and the backup-store index.
//!
//! Every effect is preceded by a `pending` step row and followed by `done`
//! (with its inverse), so a crash leaves evidence: at startup, jobs that never
//! finished are marked `interrupted`, reported by `ops.interrupted`, and their
//! completed steps become an undo record (rollback by undo). Resuming an
//! interrupted job is not implemented.

mod activity;
mod backups;
mod stacks;

use std::path::Path;
use std::sync::Arc;

use atomo_kernel::{ErrorCode, InvocationSource, KernelError, KernelResult};
use parking_lot::Mutex;
use rusqlite::{params, Connection};

use crate::model::{Action, InterruptedJob, JobState, OpKind, OpStep, UndoRecord};

pub(crate) use stacks::Stack;

fn db_error(e: rusqlite::Error) -> KernelError {
    KernelError::new(
        ErrorCode::Storage,
        format!("the operations journal failed: {e}"),
    )
}

fn json_error(e: serde_json::Error) -> KernelError {
    KernelError::internal(format!("the operations journal holds invalid data: {e}"))
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// The serialized name of a serde unit enum (`InvocationSource`, `OpKind`…).
fn enum_name(value: impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Lifecycle of a journaled step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepStatus {
    /// Written before the effect: if still pending after a crash, the
    /// effect may or may not have happened.
    Pending,
    Done,
    Failed,
}

impl StepStatus {
    fn as_str(self) -> &'static str {
        match self {
            StepStatus::Pending => "pending",
            StepStatus::Done => "done",
            StepStatus::Failed => "failed",
        }
    }
}

/// Job states only the journal knows (the others are [`JobState`] names).
const RUNNING: &str = "running";
const INTERRUPTED: &str = "interrupted";

#[derive(Clone)]
pub(crate) struct Journal(Arc<Mutex<Connection>>);

impl Journal {
    /// `None` opens an in-memory journal. Opening detects interrupted jobs.
    pub fn open(dir: Option<&Path>) -> KernelResult<Journal> {
        let conn = match dir {
            Some(dir) => {
                std::fs::create_dir_all(dir).map_err(|e| {
                    KernelError::new(
                        ErrorCode::Io,
                        format!("cannot create {}: {e}", dir.display()),
                    )
                })?;
                let conn = Connection::open(dir.join("journal.db")).map_err(db_error)?;
                conn.pragma_update(None, "journal_mode", "WAL")
                    .map_err(db_error)?;
                conn.pragma_update(None, "synchronous", "NORMAL")
                    .map_err(db_error)?;
                conn
            }
            None => Connection::open_in_memory().map_err(db_error)?,
        };
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS jobs (
                 id TEXT PRIMARY KEY, kind TEXT NOT NULL, description TEXT NOT NULL,
                 principal TEXT NOT NULL, source TEXT NOT NULL, state TEXT NOT NULL,
                 created_ms INTEGER NOT NULL, finished_ms INTEGER, dismissed INTEGER NOT NULL DEFAULT 0,
                 undo_id INTEGER);
             CREATE TABLE IF NOT EXISTS steps (
                 job_id TEXT NOT NULL, seq INTEGER NOT NULL, step TEXT NOT NULL,
                 inverse TEXT, status TEXT NOT NULL, updated_ms INTEGER NOT NULL,
                 PRIMARY KEY (job_id, seq));
             CREATE TABLE IF NOT EXISTS undo (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, stack TEXT NOT NULL, job_id TEXT NOT NULL,
                 description TEXT NOT NULL, steps TEXT NOT NULL, partial INTEGER NOT NULL,
                 created_ms INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS activity (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, time_ms INTEGER NOT NULL,
                 principal TEXT NOT NULL, source TEXT NOT NULL, summary TEXT NOT NULL,
                 kind TEXT NOT NULL, job_id TEXT NOT NULL, state TEXT NOT NULL,
                 items INTEGER NOT NULL, undoable INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS backups (
                 id TEXT PRIMARY KEY, uri TEXT NOT NULL, size INTEGER NOT NULL,
                 created_ms INTEGER NOT NULL, data BLOB);",
        )
        .map_err(db_error)?;
        let journal = Journal(Arc::new(Mutex::new(conn)));
        journal.recover()?;
        Ok(journal)
    }

    /// Mark unfinished jobs interrupted; their done steps become an undo record.
    fn recover(&self) -> KernelResult<()> {
        let stale: Vec<(String, String)> = {
            let conn = self.0.lock();
            let mut stmt = conn
                .prepare("SELECT id, description FROM jobs WHERE state = ?1")
                .map_err(db_error)?;
            let rows = stmt
                .query_map([RUNNING], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(db_error)?;
            rows.collect::<Result<_, _>>().map_err(db_error)?
        };
        for (job, description) in stale {
            let inverses = self.done_inverses(&job)?;
            let undo_id = if inverses.is_empty() {
                None
            } else {
                Some(self.push(
                    Stack::Undo,
                    &UndoRecord {
                        id: 0,
                        description: format!("{description} (interrupted)"),
                        job_id: job.clone(),
                        steps: inverses,
                        created_ms: now_ms(),
                        partial: true,
                    },
                )?)
            };
            self.0
                .lock()
                .execute(
                    "UPDATE jobs SET state = ?2, finished_ms = ?3, undo_id = ?4 WHERE id = ?1",
                    params![job, INTERRUPTED, now_ms(), undo_id],
                )
                .map_err(db_error)?;
        }
        Ok(())
    }

    /// Inverses of a job's done steps, in undo order (last step first).
    fn done_inverses(&self, job: &str) -> KernelResult<Vec<OpStep>> {
        let conn = self.0.lock();
        let mut stmt = conn
            .prepare(
                "SELECT inverse FROM steps WHERE job_id = ?1 AND status = ?2
                 AND inverse IS NOT NULL ORDER BY seq DESC",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map(params![job, StepStatus::Done.as_str()], |r| {
                r.get::<_, String>(0)
            })
            .map_err(db_error)?;
        let mut out = Vec::new();
        for row in rows {
            let steps: Vec<OpStep> =
                serde_json::from_str(&row.map_err(db_error)?).map_err(json_error)?;
            out.extend(steps);
        }
        Ok(out)
    }

    pub fn begin_job(
        &self,
        id: &str,
        kind: OpKind,
        description: &str,
        principal: &str,
        source: InvocationSource,
    ) -> KernelResult<()> {
        self.0
            .lock()
            .execute(
                "INSERT OR REPLACE INTO jobs (id, kind, description, principal, source, state, created_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    enum_name(kind),
                    description,
                    principal,
                    enum_name(source),
                    RUNNING,
                    now_ms()
                ],
            )
            .map_err(db_error)?;
        Ok(())
    }

    /// Before the effect.
    pub fn step_pending(&self, job: &str, seq: u64, step: &OpStep) -> KernelResult<()> {
        let json = serde_json::to_string(step).map_err(json_error)?;
        self.0
            .lock()
            .execute(
                "INSERT OR REPLACE INTO steps (job_id, seq, step, status, updated_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    job,
                    seq as i64,
                    json,
                    StepStatus::Pending.as_str(),
                    now_ms()
                ],
            )
            .map_err(db_error)?;
        Ok(())
    }

    /// After the effect, with what undoes it (in execution order).
    pub fn step_done(&self, job: &str, seq: u64, inverse: &[OpStep]) -> KernelResult<()> {
        let inverse = if inverse.is_empty() {
            None
        } else {
            Some(serde_json::to_string(inverse).map_err(json_error)?)
        };
        self.0
            .lock()
            .execute(
                "UPDATE steps SET status = ?3, inverse = ?4, updated_ms = ?5
                 WHERE job_id = ?1 AND seq = ?2",
                params![
                    job,
                    seq as i64,
                    StepStatus::Done.as_str(),
                    inverse,
                    now_ms()
                ],
            )
            .map_err(db_error)?;
        Ok(())
    }

    /// The effect failed (nothing happened, or it was rolled back).
    pub fn step_failed(&self, job: &str, seq: u64) -> KernelResult<()> {
        self.0
            .lock()
            .execute(
                "UPDATE steps SET status = ?3, updated_ms = ?4 WHERE job_id = ?1 AND seq = ?2",
                params![job, seq as i64, StepStatus::Failed.as_str(), now_ms()],
            )
            .map_err(db_error)?;
        Ok(())
    }

    pub fn finish_job(&self, id: &str, state: JobState, undo_id: Option<i64>) -> KernelResult<()> {
        let conn = self.0.lock();
        conn.execute(
            "UPDATE jobs SET state = ?2, finished_ms = ?3, undo_id = ?4 WHERE id = ?1",
            params![id, enum_name(state), now_ms(), undo_id],
        )
        .map_err(db_error)?;
        // The steps were only needed until the job finished (crash evidence).
        conn.execute("DELETE FROM steps WHERE job_id = ?1", [id])
            .map_err(db_error)?;
        Ok(())
    }

    pub fn interrupted(&self) -> KernelResult<Vec<InterruptedJob>> {
        let jobs: Vec<(String, String, String, i64, Option<i64>)> = {
            let conn = self.0.lock();
            let mut stmt = conn
                .prepare(
                    "SELECT id, description, principal, created_ms, undo_id FROM jobs
                     WHERE state = ?1 AND dismissed = 0 ORDER BY created_ms DESC",
                )
                .map_err(db_error)?;
            let rows = stmt
                .query_map([INTERRUPTED], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .map_err(db_error)?;
            rows.collect::<Result<_, _>>().map_err(db_error)?
        };
        let mut out = Vec::new();
        for (job_id, description, principal, created_ms, undo_id) in jobs {
            let conn = self.0.lock();
            let done: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM steps WHERE job_id = ?1 AND status = ?2",
                    params![job_id, StepStatus::Done.as_str()],
                    |r| r.get(0),
                )
                .map_err(db_error)?;
            let mut stmt = conn
                .prepare("SELECT step FROM steps WHERE job_id = ?1 AND status = ?2 ORDER BY seq")
                .map_err(db_error)?;
            let pending = stmt
                .query_map(params![job_id, StepStatus::Pending.as_str()], |r| {
                    r.get::<_, String>(0)
                })
                .map_err(db_error)?
                .filter_map(|s| s.ok())
                .filter_map(|s| serde_json::from_str::<OpStep>(&s).ok())
                .map(|s| s.action)
                .collect::<Vec<Action>>();
            out.push(InterruptedJob {
                job_id,
                description,
                principal,
                created_ms,
                done_steps: done as u64,
                pending,
                undo_id,
            });
        }
        Ok(out)
    }

    pub fn dismiss_interrupted(&self, id: &str) -> KernelResult<bool> {
        let conn = self.0.lock();
        let n = conn
            .execute(
                "UPDATE jobs SET dismissed = 1 WHERE id = ?1 AND state = ?2",
                params![id, INTERRUPTED],
            )
            .map_err(db_error)?;
        if n > 0 {
            conn.execute("DELETE FROM steps WHERE job_id = ?1", [id])
                .map_err(db_error)?;
        }
        Ok(n > 0)
    }
}
