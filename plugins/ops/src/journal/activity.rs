//! The activity log: one entry per finished job.

use atomo_kernel::{InvocationSource, KernelResult};
use rusqlite::params;
use serde::de::DeserializeOwned;

use super::{db_error, enum_name, Journal};
use crate::model::{ActivityEntry, JobState, OpKind};

/// Parse a serialized unit-enum name, or fall back to `default`.
fn parse_enum<T: DeserializeOwned>(name: String, default: T) -> T {
    serde_json::from_value(serde_json::Value::String(name)).unwrap_or(default)
}

impl Journal {
    pub fn append_activity(&self, e: &ActivityEntry) -> KernelResult<i64> {
        let conn = self.0.lock();
        conn.execute(
            "INSERT INTO activity (time_ms, principal, source, summary, kind, job_id, state, items, undoable)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                e.time_ms,
                e.principal,
                enum_name(e.source),
                e.summary,
                enum_name(e.kind),
                e.job_id,
                enum_name(e.state),
                e.items as i64,
                e.undoable
            ],
        )
        .map_err(db_error)?;
        Ok(conn.last_insert_rowid())
    }

    pub fn activity(&self, limit: u32) -> KernelResult<Vec<ActivityEntry>> {
        let conn = self.0.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, time_ms, principal, source, summary, kind, job_id, state, items, undoable
                 FROM activity ORDER BY id DESC LIMIT ?1",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map([limit], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, bool>(9)?,
                ))
            })
            .map_err(db_error)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, time_ms, principal, source, summary, kind, job_id, state, items, undoable) =
                row.map_err(db_error)?;
            out.push(ActivityEntry {
                id,
                time_ms,
                principal,
                source: parse_enum(source, InvocationSource::Plugin),
                summary,
                kind: parse_enum(kind, OpKind::Copy),
                job_id,
                state: parse_enum(state, JobState::Completed),
                items: items as u64,
                undoable,
            });
        }
        Ok(out)
    }
}
