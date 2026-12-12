//! The OS trash, with restore (undo depends on it).
//!
//! - **macOS:** `-[NSFileManager trashItemAtURL:resultingItemURL:error:]`
//!   returns where the item landed (`~/.Trash/name 12-34-56.txt`, or the
//!   volume's `.Trashes`); the token is that location, and restore renames it
//!   back without clobbering.
//! - **Windows and freedesktop (Linux, BSD):** the `trash` crate deletes, then
//!   its `os_limited::list` finds the new trash item for the original path
//!   (newest deletion time); the token is the item id (the `.trashinfo` path
//!   on freedesktop, the shell parsing name on Windows), and restore uses
//!   `os_limited::restore_all`.

use std::path::Path;

use atomo_vfs::{VfsError, VfsResult};

/// Move `path` to the trash; returns the token for [`restore`].
pub fn trash(path: &Path) -> VfsResult<String> {
    imp::trash(path)
}

/// Put the item identified by `token` back at `original` (never clobbering).
/// `not-found` if the item left the trash (checked first), `already-exists`
/// if something took its place.
pub fn restore(token: &str, original: &Path) -> VfsResult<()> {
    imp::restore(token, original)
}

fn ensure_free(original: &Path) -> VfsResult<()> {
    if std::fs::symlink_metadata(original).is_ok() {
        return Err(VfsError::AlreadyExists(original.display().to_string()));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
mod imp {
    use std::path::{Path, PathBuf};

    use atomo_vfs::{Url, VfsError, VfsResult};
    use objc2::rc::{autoreleasepool, Retained};
    use objc2_foundation::{NSError, NSFileManager, NSURL};

    fn ns_error(e: &NSError, path: &Path) -> VfsError {
        // NSCocoaErrorDomain codes.
        const NO_SUCH_FILE: isize = 4;
        const READ_NO_SUCH_FILE: isize = 260;
        const NO_PERMISSION: isize = 513;
        const READ_NO_PERMISSION: isize = 257;
        const FEATURE_UNSUPPORTED: isize = 3328;
        let what = path.display().to_string();
        match e.code() {
            NO_SUCH_FILE | READ_NO_SUCH_FILE => VfsError::NotFound(what),
            NO_PERMISSION | READ_NO_PERMISSION => VfsError::PermissionDenied(what),
            FEATURE_UNSUPPORTED => {
                VfsError::Unsupported(format!("{what}: this volume has no trash"))
            }
            _ => VfsError::Io(format!("{what}: {}", e.localizedDescription())),
        }
    }

    pub fn trash(path: &Path) -> VfsResult<String> {
        // `trashItemAtURL` follows nothing and reports a missing item with a
        // Cocoa error; check first for a precise category.
        std::fs::symlink_metadata(path).map_err(|e| VfsError::from_io(e, path.display()))?;
        let landed: PathBuf = autoreleasepool(|_| {
            let url = NSURL::from_file_path(path).ok_or_else(|| {
                VfsError::InvalidUri(format!("{} is not representable", path.display()))
            })?;
            let mut out: Option<Retained<NSURL>> = None;
            NSFileManager::defaultManager()
                .trashItemAtURL_resultingItemURL_error(&url, Some(&mut out))
                .map_err(|e| ns_error(&e, path))?;
            out.and_then(|u| u.to_file_path()).ok_or_else(|| {
                VfsError::Io(format!(
                    "{}: the trash did not say where it went",
                    path.display()
                ))
            })
        })?;
        Url::from_file_path(&landed)
            .map(String::from)
            .map_err(|()| VfsError::Io(format!("{} has no file URI", landed.display())))
    }

    pub fn restore(token: &str, original: &Path) -> VfsResult<()> {
        let trashed = Url::parse(token)
            .ok()
            .and_then(|u| u.to_file_path().ok())
            .ok_or_else(|| VfsError::NotFound(format!("trash token {token}")))?;
        std::fs::symlink_metadata(&trashed).map_err(|_| {
            VfsError::NotFound(format!("{} is no longer in the trash", original.display()))
        })?;
        super::ensure_free(original)?;
        crate::io::rename_noreplace(&trashed, original)
            .map_err(|e| VfsError::from_io(e, original.display()))
    }
}

#[cfg(any(
    windows,
    all(
        unix,
        not(target_os = "macos"),
        not(target_os = "ios"),
        not(target_os = "android")
    )
))]
mod imp {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};

    use atomo_vfs::{VfsError, VfsResult};
    use trash::os_limited;

    fn err(e: trash::Error, path: &Path) -> VfsError {
        let what = path.display().to_string();
        match e {
            trash::Error::CouldNotAccess { .. } => VfsError::NotFound(what),
            trash::Error::RestoreCollision { .. } | trash::Error::RestoreTwins { .. } => {
                VfsError::AlreadyExists(what)
            }
            trash::Error::TargetedRoot => VfsError::PermissionDenied(what),
            e => VfsError::Io(format!("{what}: {e}")),
        }
    }

    /// The trash crate records the canonical parent; match against it.
    fn canonical_original(path: &Path) -> PathBuf {
        let parent = path.parent().and_then(|p| std::fs::canonicalize(p).ok());
        match (parent, path.file_name()) {
            (Some(p), Some(n)) => p.join(n),
            _ => path.to_owned(),
        }
    }

    fn id(item: &trash::TrashItem) -> String {
        item.id.to_string_lossy().into_owned()
    }

    pub fn trash(path: &Path) -> VfsResult<String> {
        std::fs::symlink_metadata(path).map_err(|e| VfsError::from_io(e, path.display()))?;
        let original = canonical_original(path);
        let before: HashSet<String> = os_limited::list()
            .map_err(|e| err(e, path))?
            .iter()
            .filter(|i| i.original_path() == original)
            .map(id)
            .collect();
        trash::delete(path).map_err(|e| err(e, path))?;
        os_limited::list()
            .map_err(|e| err(e, path))?
            .into_iter()
            .filter(|i| i.original_path() == original && !before.contains(&id(i)))
            .max_by_key(|i| i.time_deleted)
            .map(|i| id(&i))
            .ok_or_else(|| {
                VfsError::Io(format!(
                    "{}: trashed, but not found in the trash",
                    path.display()
                ))
            })
    }

    pub fn restore(token: &str, original: &Path) -> VfsResult<()> {
        let item = os_limited::list()
            .map_err(|e| err(e, original))?
            .into_iter()
            .find(|i| id(i) == token)
            .ok_or_else(|| {
                VfsError::NotFound(format!("{} is no longer in the trash", original.display()))
            })?;
        super::ensure_free(original)?;
        if !original.parent().is_some_and(Path::exists) {
            return Err(VfsError::NotFound(format!(
                "{}: its folder is gone",
                original.display()
            )));
        }
        os_limited::restore_all([item]).map_err(|e| err(e, original))
    }
}

#[cfg(not(any(
    target_os = "macos",
    windows,
    all(unix, not(target_os = "ios"), not(target_os = "android"))
)))]
mod imp {
    use std::path::Path;

    use atomo_vfs::{VfsError, VfsResult};

    pub fn trash(_path: &Path) -> VfsResult<String> {
        Err(VfsError::unsupported("trash on this platform"))
    }

    pub fn restore(_token: &str, _original: &Path) -> VfsResult<()> {
        Err(VfsError::unsupported("trash on this platform"))
    }
}
