//! Handle-relative resolution and the provider operations built on it.

use std::ffi::{CString, OsString};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::path::{Component, Path, PathBuf};

use atomo_vfs::{
    Access, Batch, BatchSender, Confinement, Entry, FileWriter, Url, VfsError, VfsResult,
    WriteMode, BATCH_SIZE, FIRST_BATCH_SIZE,
};
use rayon::prelude::*;
use tokio_util::sync::CancellationToken;

use super::sys::{self, file_type, FileType};
use super::writer::ConfinedWriter;
use super::{denied, pick_root, target_access, write_access, FinalLink, MAX_HOPS};
use crate::io::{cancelled_or, LocalReader};
use crate::meta::entry_from_stat;

/// A location resolved inside the grants: the parent's handle, the final
/// name, and the (lexical, symlink-resolved) path for messages.
pub struct Located {
    pub dir: OwnedFd,
    pub name: CString,
    pub path: PathBuf,
}

impl Located {
    pub fn fd(&self) -> RawFd {
        self.dir.as_raw_fd()
    }

    pub fn name_string(&self) -> String {
        sys::os_str(&self.name).to_string_lossy().into_owned()
    }

    pub fn stat(&self) -> io::Result<libc::stat> {
        sys::fstatat(self.fd(), &self.name)
    }
}

fn io_err(path: &Path) -> impl Fn(io::Error) -> VfsError + '_ {
    move |e| VfsError::from_io(e, path.display())
}

/// Resolve `.` and `..` lexically (clamped at the root).
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                if out.parent().is_some() {
                    out.pop();
                }
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// May the walk continue at `target` (a symlink's resolved location)?
fn follow_ok(c: &dyn Confinement, access: Access, target: &Path) -> VfsResult<()> {
    let url = Url::from_file_path(target).map_err(|()| denied(c, target))?;
    let url = atomo_vfs::uri::canonicalize(url.as_str())?;
    if c.permits(access, &url) {
        Ok(())
    } else {
        Err(VfsError::PermissionDenied(format!(
            "a symlink leads to {}, outside the folders {} may use",
            target.display(),
            c.principal()
        )))
    }
}

/// The symlink target of `dir/name` resolved against `here`, if it is a link.
fn link_target(dir: RawFd, name: &std::ffi::CStr, here: &Path) -> io::Result<Option<PathBuf>> {
    if file_type(&sys::fstatat(dir, name)?) != FileType::Symlink {
        return Ok(None);
    }
    let t = sys::readlinkat(dir, name)?;
    Ok(Some(lexical(&if t.is_absolute() {
        t
    } else {
        here.join(t)
    })))
}

/// Resolve `path` for `access` from a granted root's handle, judging every
/// symlink met on the way (see the module docs).
pub fn locate(
    c: &dyn Confinement,
    access: Access,
    path: &Path,
    last: FinalLink,
) -> VfsResult<Located> {
    locate_hops(c, access, path, last, 0)
}

fn locate_hops(
    c: &dyn Confinement,
    access: Access,
    path: &Path,
    last: FinalLink,
    hops: usize,
) -> VfsResult<Located> {
    if hops > MAX_HOPS {
        return Err(VfsError::Io(format!(
            "{}: too many levels of symbolic links",
            path.display()
        )));
    }
    let err = io_err(path);
    let (root, rest) = pick_root(c, access, path)?;
    let follow = |target: PathBuf, after: &[OsString]| -> VfsResult<Located> {
        let full = after.iter().fold(target, |p, r| p.join(r));
        follow_ok(c, access, &full)?;
        locate_hops(c, access, &full, last, hops + 1)
    };
    let follow_final = last == FinalLink::Follow;
    if rest.is_empty() {
        // The root itself: its parent is trusted, as the grant names this path.
        let (Some(parent), Some(name)) = (root.parent(), root.file_name()) else {
            return Ok(Located {
                dir: sys::open_dir_ambient(&root).map_err(&err)?,
                name: c".".to_owned(),
                path: root,
            });
        };
        let dir = sys::open_dir_ambient(parent).map_err(&err)?;
        let name = sys::cstr(name).map_err(&err)?;
        if follow_final {
            if let Some(t) = link_target(dir.as_raw_fd(), &name, parent).ok().flatten() {
                return follow(t, &[]);
            }
        }
        return Ok(Located {
            dir,
            name,
            path: root,
        });
    }
    let mut dir = sys::open_dir_ambient(&root).map_err(&err)?;
    let mut here = root;
    for (i, comp) in rest.iter().enumerate() {
        let name = sys::cstr(comp).map_err(&err)?;
        if i + 1 == rest.len() {
            if follow_final {
                if let Some(t) = link_target(dir.as_raw_fd(), &name, &here).ok().flatten() {
                    return follow(t, &[]);
                }
            }
            here.push(comp);
            return Ok(Located {
                dir,
                name,
                path: here,
            });
        }
        match sys::open_subdir(dir.as_raw_fd(), &name) {
            Ok(next) => {
                dir = next;
                here.push(comp);
            }
            // O_NOFOLLOW refused a symlink (possibly swapped in just now):
            // judge where it leads like any other link.
            Err(e) => match link_target(dir.as_raw_fd(), &name, &here) {
                Ok(Some(t)) => return follow(t, &rest[i + 1..]),
                _ => return Err(err(e)),
            },
        }
    }
    unreachable!("the loop returns at the last component")
}

/// Whether the symlink at `path` leads to a directory; symlinks are only
/// followed inside the grants.
fn link_is_dir(c: &dyn Confinement, path: &Path) -> bool {
    locate(c, Access::Read, path, FinalLink::Follow)
        .and_then(|t| t.stat().map_err(io_err(path)))
        .is_ok_and(|s| file_type(&s) == FileType::Dir)
}

pub fn stat(c: &dyn Confinement, path: &Path, uri: &Url) -> VfsResult<Entry> {
    let l = locate(c, Access::Read, path, FinalLink::NoFollow)?;
    let st = l.stat().map_err(|e| VfsError::from_io(e, uri))?;
    let link_to_dir = file_type(&st) == FileType::Symlink && link_is_dir(c, &l.path);
    Ok(entry_from_stat(l.name_string(), &st, link_to_dir))
}

pub fn read_link(c: &dyn Confinement, path: &Path, uri: &Url) -> VfsResult<String> {
    let l = locate(c, Access::Read, path, FinalLink::NoFollow)?;
    sys::readlinkat(l.fd(), &l.name)
        .map(|t| t.to_string_lossy().into_owned())
        .map_err(|e| VfsError::from_io(e, uri))
}

pub fn open_reader(c: &dyn Confinement, path: &Path, uri: &Url) -> VfsResult<LocalReader> {
    let l = locate(c, Access::Read, path, FinalLink::Follow)?;
    let fd = sys::openat(l.fd(), &l.name, libc::O_RDONLY | libc::O_NONBLOCK, 0)
        .map_err(|e| VfsError::from_io(e, uri))?;
    LocalReader::from_file(File::from(fd), l.name_string(), &l.path, uri)
}

pub fn list(
    c: &dyn Confinement,
    path: &Path,
    uri: &Url,
    tx: &BatchSender,
    cancel: &CancellationToken,
) -> VfsResult<()> {
    let err = |e| VfsError::from_io(e, uri);
    let l = locate(c, Access::Read, path, FinalLink::Follow)?;
    let dir = sys::open_subdir(l.fd(), &l.name).map_err(err)?;
    let names = sys::read_names(&dir).map_err(err)?;
    let dfd = dir.as_raw_fd();
    let mut batch_size = FIRST_BATCH_SIZE;
    let mut at = 0;
    loop {
        let end = (at + batch_size).min(names.len());
        let entries: Vec<Entry> = names[at..end]
            .par_iter()
            .filter_map(|n| {
                let st = sys::fstatat(dfd, n).ok()?;
                let name = sys::os_str(n).to_string_lossy().into_owned();
                let link_to_dir =
                    file_type(&st) == FileType::Symlink && link_is_dir(c, &l.path.join(&name));
                Some(entry_from_stat(name, &st, link_to_dir))
            })
            .collect();
        let done = end >= names.len();
        if cancel.is_cancelled() || tx.blocking_send(Ok(Batch { entries, done })).is_err() || done {
            return Ok(());
        }
        at = end;
        batch_size = BATCH_SIZE;
    }
}

pub fn open_writer(
    c: &dyn Confinement,
    path: &Path,
    uri: &Url,
    mode: WriteMode,
) -> VfsResult<Box<dyn FileWriter>> {
    let l = locate(c, write_access(mode), path, FinalLink::NoFollow)?;
    match l.stat() {
        Ok(_) if mode == WriteMode::CreateNew => {
            return Err(VfsError::AlreadyExists(uri.to_string()))
        }
        Ok(st) if file_type(&st) == FileType::Dir => {
            return Err(VfsError::IsADirectory(uri.to_string()))
        }
        Ok(st) if st.st_mode & 0o222 == 0 => {
            return Err(VfsError::PermissionDenied(uri.to_string()))
        }
        _ => {}
    }
    Ok(Box::new(ConfinedWriter::create(l, mode, uri)?))
}

pub fn create_dir(c: &dyn Confinement, path: &Path, uri: &Url) -> VfsResult<Entry> {
    let err = |e| VfsError::from_io(e, uri);
    let l = locate(c, Access::Create, path, FinalLink::NoFollow)?;
    sys::mkdirat(l.fd(), &l.name).map_err(err)?;
    let st = l.stat().map_err(err)?;
    Ok(entry_from_stat(l.name_string(), &st, false))
}

pub fn rename(
    c: &dyn Confinement,
    from: &Path,
    to: &Path,
    overwrite: bool,
    to_uri: &Url,
) -> VfsResult<Entry> {
    let err = |e| VfsError::from_io(e, to_uri);
    let src = locate(c, Access::Write, from, FinalLink::NoFollow)?;
    let dst = locate(c, target_access(overwrite), to, FinalLink::NoFollow)?;
    let s = src.stat().map_err(io_err(from))?;
    let same = dst
        .stat()
        .is_ok_and(|d| d.st_dev == s.st_dev && d.st_ino == s.st_ino);
    if overwrite || same {
        // `same`: a case-only rename on a case-insensitive volume is not a conflict.
        sys::renameat(src.fd(), &src.name, dst.fd(), &dst.name).map_err(err)?;
    } else {
        sys::renameat_noreplace(src.fd(), &src.name, dst.fd(), &dst.name).map_err(err)?;
    }
    let st = dst.stat().map_err(err)?;
    Ok(entry_from_stat(dst.name_string(), &st, false))
}

pub fn delete(
    c: &dyn Confinement,
    path: &Path,
    recursive: bool,
    cancel: &CancellationToken,
    uri: &Url,
) -> VfsResult<()> {
    let err = |e| VfsError::from_io(e, uri);
    let l = locate(c, Access::Write, path, FinalLink::NoFollow)?;
    let st = l.stat().map_err(err)?;
    if file_type(&st) != FileType::Dir {
        return sys::unlink_file_at(l.fd(), &l.name).map_err(err);
    }
    if !recursive {
        return sys::remove_dir_at(l.fd(), &l.name).map_err(err);
    }
    remove_tree_at(l.fd(), &l.name, cancel).map_err(|e| cancelled_or(cancel, err(e)))
}

/// Depth-first removal by handle; never follows symlinks.
fn remove_tree_at(dir: RawFd, name: &std::ffi::CStr, cancel: &CancellationToken) -> io::Result<()> {
    let sub = sys::open_subdir(dir, name)?;
    for child in sys::read_names(&sub)? {
        if cancel.is_cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let st = sys::fstatat(sub.as_raw_fd(), &child)?;
        if file_type(&st) == FileType::Dir {
            remove_tree_at(sub.as_raw_fd(), &child, cancel)?;
        } else {
            sys::unlink_file_at(sub.as_raw_fd(), &child)?;
        }
    }
    sys::remove_dir_at(dir, name)
}

/// The real path of a located entry, for path-based OS APIs (trash,
/// restore, free space).
pub fn real_path(
    c: &dyn Confinement,
    access: Access,
    path: &Path,
    last: FinalLink,
) -> VfsResult<PathBuf> {
    let l = locate(c, access, path, last)?;
    let parent = sys::fd_path(l.fd()).map_err(io_err(path))?;
    Ok(if l.name.as_bytes() == b"." {
        parent
    } else {
        parent.join(sys::os_str(&l.name))
    })
}

/// Check that `path` is a directory a confined caller may watch, and
/// return its real path.
pub fn watch_path(c: &dyn Confinement, path: &Path) -> VfsResult<PathBuf> {
    let l = locate(c, Access::Read, path, FinalLink::Follow)?;
    let dir = sys::open_subdir(l.fd(), &l.name).map_err(io_err(path))?;
    sys::fd_path(dir.as_raw_fd()).map_err(io_err(path))
}
