//! Mutations through the router: each is capability-checked, validates the
//! target name and publishes the change.

use tokio_util::sync::CancellationToken;
use url::Url;

use crate::provider::{CopyOptions, TrashRecord};
use crate::{uri, Capabilities, ChangeKind, Entry, Vfs, VfsError, VfsResult};

impl Vfs {
    pub async fn create_dir(&self, uri: impl AsRef<str>) -> VfsResult<Entry> {
        let (p, url) = self.resolve(uri.as_ref())?;
        Self::require(&*p, Capabilities::WRITE, "creating folders")?;
        Self::validate_target(&url)?;
        let entry = p.create_dir(&url).await?;
        self.publish(self.change_for(&url, ChangeKind::Created));
        Ok(entry)
    }

    /// Create `uri` and any missing ancestors; an existing directory is fine.
    pub async fn create_dir_all(&self, uri: impl AsRef<str>) -> VfsResult<Entry> {
        let url = uri::canonicalize(uri.as_ref())?;
        let mut missing = Vec::new();
        let mut at = url.clone();
        loop {
            match self.stat(&at).await {
                Ok(e) if e.is_navigable() => break,
                Ok(_) => return Err(VfsError::NotADirectory(at.to_string())),
                Err(VfsError::NotFound(_)) => {
                    let parent =
                        uri::parent(&at).ok_or_else(|| VfsError::NotFound(at.to_string()))?;
                    missing.push(std::mem::replace(&mut at, parent));
                }
                Err(e) => return Err(e),
            }
        }
        for dir in missing.into_iter().rev() {
            match self.create_dir(&dir).await {
                Ok(_) | Err(VfsError::AlreadyExists(_)) => {}
                Err(e) => return Err(e),
            }
        }
        self.stat(&url).await
    }

    /// Rename or move within one provider (see [`Provider::rename`]). Across
    /// providers: `unsupported` (copy, then delete).
    pub async fn rename(
        &self,
        from: impl AsRef<str>,
        to: impl AsRef<str>,
        overwrite: bool,
    ) -> VfsResult<Entry> {
        let (p, from) = self.resolve(from.as_ref())?;
        let to = uri::canonicalize(to.as_ref())?;
        Self::same_provider(&from, &to, "rename")?;
        Self::require(&*p, Capabilities::RENAME, "renaming")?;
        Self::validate_target(&to)?;
        self.refuse_into_itself(&from, &to)?;
        let entry = p.rename(&from, &to, overwrite).await?;
        self.publish(self.change_for(&from, ChangeKind::Removed));
        self.publish(self.change_for(&to, ChangeKind::Created));
        Ok(entry)
    }

    /// Delete permanently (see [`Provider::delete`]).
    pub async fn delete(
        &self,
        uri: impl AsRef<str>,
        recursive: bool,
        cancel: &CancellationToken,
    ) -> VfsResult<()> {
        let (p, url) = self.resolve(uri.as_ref())?;
        Self::require(&*p, Capabilities::WRITE, "deleting")?;
        if uri::parent(&url).is_none() {
            return Err(VfsError::PermissionDenied(format!(
                "{url} is a root and cannot be deleted"
            )));
        }
        let result = p.delete(&url, recursive, cancel).await;
        // A cancelled recursive delete removed some children: refresh either way.
        if result.is_ok() || recursive {
            self.publish(self.change_for(&url, ChangeKind::Removed));
        }
        result
    }

    /// Move to the trash; keep the record to [`Vfs::restore`] (undo).
    pub async fn trash(&self, uri: impl AsRef<str>) -> VfsResult<TrashRecord> {
        let (p, url) = self.resolve(uri.as_ref())?;
        Self::require(&*p, Capabilities::TRASH, "moving to the trash")?;
        if uri::parent(&url).is_none() {
            return Err(VfsError::PermissionDenied(format!(
                "{url} is a root and cannot be moved to the trash"
            )));
        }
        let record = p.trash(&url).await?;
        self.publish(self.change_for(&url, ChangeKind::Removed));
        Ok(record)
    }

    pub async fn restore(&self, record: &TrashRecord) -> VfsResult<Entry> {
        let (p, url) = self.resolve(&record.original)?;
        Self::require(&*p, Capabilities::TRASH, "restoring from the trash")?;
        let entry = p.restore(record).await?;
        self.publish(self.change_for(&url, ChangeKind::Created));
        Ok(entry)
    }

    /// Copy inside one provider (clone / reflink / server-side). Across
    /// providers, or without `server-side-copy`: `unsupported` (stream it).
    pub async fn copy(
        &self,
        from: impl AsRef<str>,
        to: impl AsRef<str>,
        options: CopyOptions,
        cancel: &CancellationToken,
    ) -> VfsResult<Entry> {
        let (p, from) = self.resolve(from.as_ref())?;
        let to = uri::canonicalize(to.as_ref())?;
        Self::same_provider(&from, &to, "copy")?;
        Self::require(&*p, Capabilities::SERVER_SIDE_COPY, "copying in place")?;
        Self::validate_target(&to)?;
        self.refuse_into_itself(&from, &to)?;
        let result = p.copy(&from, &to, options, cancel).await;
        if result.is_ok() {
            self.publish(self.change_for(&to, ChangeKind::Created));
        }
        result
    }

    /// Names used to create entries are validated with the host's rules.
    pub(super) fn validate_target(url: &Url) -> VfsResult<()> {
        let name = uri::file_name(url)
            .ok_or_else(|| VfsError::InvalidUri(format!("{url} is a root and has no name")))?;
        uri::validate_name(&name)
    }

    fn same_provider(from: &Url, to: &Url, what: &str) -> VfsResult<()> {
        if from.scheme() == to.scheme() {
            Ok(())
        } else {
            Err(VfsError::Unsupported(format!(
                "cannot {what} from `{}` to `{}` directly: they are different providers",
                from.scheme(),
                to.scheme()
            )))
        }
    }

    fn refuse_into_itself(&self, from: &Url, to: &Url) -> VfsResult<()> {
        let (f, t) = (self.key_of(from), self.key_of(to));
        if t.len() > f.len() && t.starts_with(&*f) && t.as_bytes()[f.len()] == b'/' {
            return Err(VfsError::InvalidUri(format!(
                "cannot put {from} inside itself ({to})"
            )));
        }
        Ok(())
    }
}
