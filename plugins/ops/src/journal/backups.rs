//! The backup-store index (and the snapshots themselves when there is no
//! data directory).

use atomo_kernel::KernelResult;
use rusqlite::{params, OptionalExtension};

use super::{db_error, now_ms, Journal};

impl Journal {
    pub fn add_backup(
        &self,
        id: &str,
        uri: &str,
        size: u64,
        data: Option<&[u8]>,
    ) -> KernelResult<()> {
        self.0
            .lock()
            .execute(
                "INSERT INTO backups (id, uri, size, created_ms, data) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, uri, size as i64, now_ms(), data],
            )
            .map_err(db_error)?;
        Ok(())
    }

    pub fn backup_data(&self, id: &str) -> KernelResult<Option<(u64, Option<Vec<u8>>)>> {
        self.0
            .lock()
            .query_row("SELECT size, data FROM backups WHERE id = ?1", [id], |r| {
                Ok((r.get::<_, i64>(0)? as u64, r.get::<_, Option<Vec<u8>>>(1)?))
            })
            .optional()
            .map_err(db_error)
    }

    /// Backups oldest first: `(id, size)`.
    pub fn backups(&self) -> KernelResult<Vec<(String, u64)>> {
        let conn = self.0.lock();
        let mut stmt = conn
            .prepare("SELECT id, size FROM backups ORDER BY created_ms, rowid")
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)))
            .map_err(db_error)?;
        rows.collect::<Result<_, _>>().map_err(db_error)
    }

    pub fn remove_backup(&self, id: &str) -> KernelResult<()> {
        self.0
            .lock()
            .execute("DELETE FROM backups WHERE id = ?1", [id])
            .map_err(db_error)?;
        Ok(())
    }
}
