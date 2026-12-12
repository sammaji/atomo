//! Whole-file writes with optimistic concurrency.

use super::ScopedVfs;
use crate::{uri, Access, Entry, VfsError, VfsResult, WriteOptions};

/// What a caller expects to replace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expect {
    /// Create the file, or replace whatever is there.
    Anything,
    /// Replace only the file with this version (from a read or stat).
    Version(u64),
}

impl ScopedVfs {
    /// Create or atomically replace the file at `u` with `data`. With
    /// [`Expect::Version`], fail `conflict` if the file is gone or changed.
    /// The version is checked when the write starts and again just before
    /// it becomes visible, which narrows (but cannot close) the window for
    /// a change by another program in between.
    pub async fn write_file(
        &self,
        u: impl AsRef<str>,
        data: Vec<u8>,
        expect: Expect,
    ) -> VfsResult<Entry> {
        let url = uri::canonicalize(u.as_ref())?;
        let u = url.as_str();
        // Creating is the least any write needs; replacing needs more.
        self.authorize(Access::Create, &[u]).await?;
        let current = self.current_version(u).await?;
        check(u, expect, current)?;
        let options = if current.is_some() {
            WriteOptions::overwrite()
        } else {
            WriteOptions::create_new()
        };
        let mut writer = self.open_writer(u, options).await?;
        writer.write(data).await?;
        if let Err(e) = check(u, expect, self.current_version(u).await?) {
            let _ = writer.abort().await;
            return Err(e);
        }
        writer.commit().await.map_err(|e| match e {
            // Someone created it since we looked.
            VfsError::AlreadyExists(m) => VfsError::Conflict(m),
            e => e,
        })
    }

    /// The version of the file at `u`, `None` if there is none.
    async fn current_version(&self, u: &str) -> VfsResult<Option<u64>> {
        match self.confine(self.vfs.stat(u)).await {
            Ok(e) if e.is_dir() => Err(VfsError::IsADirectory(u.to_owned())),
            Ok(e) => Ok(Some(e.version)),
            Err(VfsError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

fn check(u: &str, expect: Expect, current: Option<u64>) -> VfsResult<()> {
    match (expect, current) {
        (Expect::Anything, _) => Ok(()),
        // An unknown version (0) never matches.
        (Expect::Version(want), Some(have)) if want == have && have != 0 => Ok(()),
        (Expect::Version(_), Some(_)) => {
            Err(VfsError::Conflict(format!("{u} changed since it was read")))
        }
        (Expect::Version(_), None) => Err(VfsError::Conflict(format!(
            "{u} was removed since it was read"
        ))),
    }
}
