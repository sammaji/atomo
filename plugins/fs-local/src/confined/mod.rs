//! Local I/O for confined callers (a plugin acting under its scope), which
//! must not reach anything outside the folders it was granted.
//!
//! A path is never resolved through the OS in one go. The provider picks the
//! granted root that lexically contains the path, opens that root as a
//! directory handle and walks the rest one component at a time with
//! `openat(…, O_NOFOLLOW | O_DIRECTORY)`. The final operation is the `*at`
//! call relative to the parent's handle (`fstatat`, `openat`, `mkdirat`,
//! `renameat`, `unlinkat`…), so nothing can be swapped in between the check
//! and the use:
//!
//! - **`..`** never reaches here (canonical URIs have none; `to_path` refuses it).
//! - **A symlink** met on the way is read (`readlinkat`), resolved lexically,
//!   and followed only if the resolved location is permitted (inside a grant
//!   and not denied); the walk then restarts from the root holding the
//!   target. Otherwise: `permission-denied`.
//! - **A swap race** (a directory replaced by a symlink mid-walk) makes the
//!   `O_NOFOLLOW` open fail; the link is then judged like any other.
//! - **Hard links** cannot be told apart from regular files: one that
//!   already exists inside a granted folder is part of that folder. Plugins
//!   have no API to create links.
//!
//! Server-side copies are not offered to confined callers (copies are
//! streamed through confined readers and writers instead). Trash, restore
//! and watching are path-based OS APIs: they run on the *real* path of the
//! handle-resolved parent (`F_GETPATH`, `/proc/self/fd`), which narrows but
//! does not close the race (trash is recoverable; watching reveals names only).
//!
//! **Windows** is best-effort: lexical containment plus a check that the
//! canonicalized (symlinks and junctions resolved) nearest existing ancestor
//! stays inside a canonicalized root, then path-based I/O. That stops
//! symlink escapes but leaves a window between the check and the use.

#[cfg(not(unix))]
mod portable;
#[cfg(unix)]
pub(crate) mod sys;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
mod writer;

use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

use atomo_vfs::{Access, Confinement, VfsError, VfsResult, WriteMode};

#[cfg(not(unix))]
pub use portable::*;
#[cfg(unix)]
pub use unix::*;

/// Symlinks followed in one resolution before giving up (like `ELOOP`).
const MAX_HOPS: usize = 40;

/// Whether a final symlink is followed (reads) or is itself the subject
/// (stat, rename, delete).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FinalLink {
    Follow,
    NoFollow,
}

/// The access a write needs: replacing needs `Write`, creating `Create`.
fn write_access(mode: WriteMode) -> Access {
    match mode {
        WriteMode::Overwrite => Access::Write,
        WriteMode::CreateNew => Access::Create,
    }
}

/// The access a rename or copy target needs.
fn target_access(overwrite: bool) -> Access {
    write_access(if overwrite {
        WriteMode::Overwrite
    } else {
        WriteMode::CreateNew
    })
}

fn denied(c: &dyn Confinement, path: &Path) -> VfsError {
    VfsError::PermissionDenied(format!(
        "{} is outside the folders {} may use",
        path.display(),
        c.principal()
    ))
}

fn component_eq(a: &OsStr, b: &OsStr) -> bool {
    if cfg!(any(target_os = "macos", windows)) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// `path` with `root`'s components removed, if `root` contains it.
fn strip_root(path: &Path, root: &Path) -> Option<Vec<OsString>> {
    let mut p = path.components();
    for r in root.components() {
        match (r, p.next()?) {
            (Component::Normal(a), Component::Normal(b)) if component_eq(a, b) => {}
            (Component::RootDir, Component::RootDir) => {}
            (Component::Prefix(a), Component::Prefix(b))
                if component_eq(a.as_os_str(), b.as_os_str()) => {}
            _ => return None,
        }
    }
    p.map(|c| match c {
        Component::Normal(n) => Some(n.to_owned()),
        _ => None,
    })
    .collect()
}

/// The deepest granted root containing `path`, with the remaining components.
fn pick_root(
    c: &dyn Confinement,
    access: Access,
    path: &Path,
) -> VfsResult<(PathBuf, Vec<OsString>)> {
    c.roots(access)
        .iter()
        .filter_map(atomo_vfs::rights::local_path)
        .filter_map(|r| strip_root(path, &r).map(|rest| (r, rest)))
        .max_by_key(|(r, _)| r.components().count())
        .ok_or_else(|| denied(c, path))
}
