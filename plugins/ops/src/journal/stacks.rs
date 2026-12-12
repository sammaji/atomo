//! The undo and redo stacks.

use rusqlite::{params, OptionalExtension};

use super::{db_error, json_error, Journal};
use crate::model::{UndoItem, UndoRecord};
use atomo_kernel::KernelResult;

/// Which stack an undo record sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stack {
    Undo,
    Redo,
}

impl Stack {
    fn name(self) -> &'static str {
        match self {
            Stack::Undo => "undo",
            Stack::Redo => "redo",
        }
    }
}

impl Journal {
    pub fn push(&self, stack: Stack, record: &UndoRecord) -> KernelResult<i64> {
        let steps = serde_json::to_string(&record.steps).map_err(json_error)?;
        let conn = self.0.lock();
        conn.execute(
            "INSERT INTO undo (stack, job_id, description, steps, partial, created_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                stack.name(),
                record.job_id,
                record.description,
                steps,
                record.partial,
                record.created_ms
            ],
        )
        .map_err(db_error)?;
        Ok(conn.last_insert_rowid())
    }

    /// Take the most recent record off a stack.
    pub fn pop(&self, stack: Stack) -> KernelResult<Option<UndoRecord>> {
        let conn = self.0.lock();
        let row = conn
            .query_row(
                "SELECT id, description, job_id, steps, created_ms, partial FROM undo
                 WHERE stack = ?1 ORDER BY id DESC LIMIT 1",
                [stack.name()],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, bool>(5)?,
                    ))
                },
            )
            .optional()
            .map_err(db_error)?;
        let Some((id, description, job_id, steps, created_ms, partial)) = row else {
            return Ok(None);
        };
        conn.execute("DELETE FROM undo WHERE id = ?1", [id])
            .map_err(db_error)?;
        Ok(Some(UndoRecord {
            id,
            description,
            job_id,
            steps: serde_json::from_str(&steps).map_err(json_error)?,
            created_ms,
            partial,
        }))
    }

    pub fn clear(&self, stack: Stack) -> KernelResult<()> {
        self.0
            .lock()
            .execute("DELETE FROM undo WHERE stack = ?1", [stack.name()])
            .map_err(db_error)?;
        Ok(())
    }

    /// Keep the `cap` most recent records of a stack.
    pub fn prune(&self, stack: Stack, cap: u64) -> KernelResult<()> {
        self.0
            .lock()
            .execute(
                "DELETE FROM undo WHERE stack = ?1 AND id NOT IN
                 (SELECT id FROM undo WHERE stack = ?1 ORDER BY id DESC LIMIT ?2)",
                params![stack.name(), cap as i64],
            )
            .map_err(db_error)?;
        Ok(())
    }

    pub fn list(&self, stack: Stack) -> KernelResult<Vec<UndoItem>> {
        let conn = self.0.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, description, created_ms, partial FROM undo WHERE stack = ?1 ORDER BY id DESC",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map([stack.name()], |r| {
                Ok(UndoItem {
                    id: r.get(0)?,
                    description: r.get(1)?,
                    created_ms: r.get(2)?,
                    partial: r.get(3)?,
                })
            })
            .map_err(db_error)?;
        rows.collect::<Result<_, _>>().map_err(db_error)
    }
}
