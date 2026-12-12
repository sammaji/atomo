use std::fs;
use std::io;
use std::path::Path;

use atomo_vfs::{CopyOptions, Url, VfsError, VfsResult};
use tokio_util::sync::CancellationToken;

use super::{check_parent, rename_noreplace, temp_path};

/// Copy `from` to `to`, appearing atomically at `to` (built under a temp
/// name, then renamed). Files use `std::fs::copy`, which clones on APFS
/// (`fclonefileat`) and uses `copy_file_range` (reflink-capable) on Linux.
pub fn copy(
    from: &Path,
    to: &Path,
    options: CopyOptions,
    cancel: &CancellationToken,
    uri: &Url,
) -> VfsResult<()> {
    let err = |e| VfsError::from_io(e, uri);
    let meta = fs::symlink_metadata(from).map_err(err)?;
    check_parent(to, uri)?;
    let existing = fs::symlink_metadata(to).ok();
    if meta.is_dir() {
        if !options.recursive {
            return Err(VfsError::IsADirectory(uri.to_string()));
        }
        if existing.is_some() {
            return Err(VfsError::AlreadyExists(uri.to_string()));
        }
    } else if let Some(m) = &existing {
        if !options.overwrite {
            return Err(VfsError::AlreadyExists(uri.to_string()));
        }
        if m.is_dir() {
            return Err(VfsError::IsADirectory(uri.to_string()));
        }
    }
    let temp = temp_path(to);
    let result = copy_tree(from, &temp, cancel).and_then(|()| {
        if meta.is_dir() || !options.overwrite {
            rename_noreplace(&temp, to)
        } else {
            fs::rename(&temp, to)
        }
    });
    if let Err(e) = result {
        let _ = remove_tree(&temp, &CancellationToken::new());
        return Err(cancelled_or(cancel, err(e)));
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path, cancel: &CancellationToken) -> io::Result<()> {
    if cancel.is_cancelled() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let ft = fs::symlink_metadata(from)?.file_type();
    if ft.is_dir() {
        fs::create_dir(to)?;
        for child in fs::read_dir(from)? {
            let child = child?;
            copy_tree(&child.path(), &to.join(child.file_name()), cancel)?;
        }
        // Applied last: a read-only source directory would otherwise block
        // creating its children in the copy.
        let _ = fs::set_permissions(to, fs::metadata(from)?.permissions());
        Ok(())
    } else if ft.is_symlink() {
        copy_symlink(from, to)
    } else {
        fs::copy(from, to).map(drop)
    }
}

#[cfg(unix)]
fn copy_symlink(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(from)?, to)
}

#[cfg(not(unix))]
fn copy_symlink(from: &Path, to: &Path) -> io::Result<()> {
    // Creating symlinks on Windows needs privileges; copy what the link points at.
    fs::copy(from, to).map(drop)
}

/// Delete a file, symlink or empty directory; a non-empty directory only
/// with `recursive`.
pub fn delete(
    path: &Path,
    recursive: bool,
    cancel: &CancellationToken,
    uri: &Url,
) -> VfsResult<()> {
    let err = |e| VfsError::from_io(e, uri);
    let meta = fs::symlink_metadata(path).map_err(err)?;
    if !meta.is_dir() {
        return fs::remove_file(path).map_err(err);
    }
    if !recursive {
        return fs::remove_dir(path).map_err(err);
    }
    remove_tree(path, cancel).map_err(|e| cancelled_or(cancel, err(e)))
}

/// The error to report for a failed cancellable walk: a cancellation shows
/// up as an I/O error from the walk, but is reported as such.
pub fn cancelled_or(cancel: &CancellationToken, e: VfsError) -> VfsError {
    if cancel.is_cancelled() {
        VfsError::Cancelled
    } else {
        e
    }
}

/// Depth-first removal that never follows symlinks and checks `cancel`
/// between entries.
fn remove_tree(path: &Path, cancel: &CancellationToken) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !meta.is_dir() {
        return fs::remove_file(path);
    }
    for child in fs::read_dir(path)? {
        if cancel.is_cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let child = child?;
        if child.file_type()?.is_dir() {
            remove_tree(&child.path(), cancel)?;
        } else {
            fs::remove_file(child.path())?;
        }
    }
    fs::remove_dir(path)
}
