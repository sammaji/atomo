use std::fs;
use std::io;
use std::path::Path;

use atomo_vfs::{Url, VfsError, VfsResult};

use super::check_parent;

/// Rename with the provider rules: no clobbering unless `overwrite`, and a
/// case-only rename on a case-insensitive volume is not a conflict.
pub fn rename(from: &Path, to: &Path, overwrite: bool, uri: &Url) -> VfsResult<()> {
    let err = |e| VfsError::from_io(e, uri);
    fs::symlink_metadata(from).map_err(err)?;
    check_parent(to, uri)?;
    if overwrite || same_file(from, to) {
        fs::rename(from, to).map_err(err)
    } else {
        rename_noreplace(from, to).map_err(err)
    }
}

/// Rename that fails `AlreadyExists` instead of replacing, atomically where
/// the platform allows (`renamex_np(RENAME_EXCL)`, `renameat2(RENAME_NOREPLACE)`,
/// `MoveFileExW` without `REPLACE_EXISTING`). File systems without support
/// fall back to check-then-rename.
pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    match native_rename_noreplace(from, to) {
        Some(Ok(())) => Ok(()),
        Some(Err(e)) if !is_unsupported(&e) => Err(e),
        _ => {
            if fs::symlink_metadata(to).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(from, to)
        }
    }
}

fn is_unsupported(e: &io::Error) -> bool {
    #[cfg(unix)]
    if matches!(
        e.raw_os_error(),
        Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP)
    ) {
        return true;
    }
    e.kind() == io::ErrorKind::Unsupported
}

#[cfg(unix)]
fn cstr(p: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|_| io::ErrorKind::InvalidInput.into())
}

#[cfg(target_os = "macos")]
fn native_rename_noreplace(from: &Path, to: &Path) -> Option<io::Result<()>> {
    let (f, t) = match (cstr(from), cstr(to)) {
        (Ok(f), Ok(t)) => (f, t),
        (Err(e), _) | (_, Err(e)) => return Some(Err(e)),
    };
    // SAFETY: valid NUL-terminated paths.
    let r = unsafe { libc::renamex_np(f.as_ptr(), t.as_ptr(), libc::RENAME_EXCL) };
    Some(if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    })
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn native_rename_noreplace(from: &Path, to: &Path) -> Option<io::Result<()>> {
    let (f, t) = match (cstr(from), cstr(to)) {
        (Ok(f), Ok(t)) => (f, t),
        (Err(e), _) | (_, Err(e)) => return Some(Err(e)),
    };
    // SAFETY: valid NUL-terminated paths relative to the working directory.
    let r = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            f.as_ptr(),
            libc::AT_FDCWD,
            t.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    Some(if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    })
}

#[cfg(windows)]
fn native_rename_noreplace(from: &Path, to: &Path) -> Option<io::Result<()>> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    const ERROR_FILE_EXISTS: i32 = 80;
    const ERROR_ALREADY_EXISTS: i32 = 183;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (f, t) = (wide(from), wide(to));
    // Without MOVEFILE_REPLACE_EXISTING, MoveFileExW fails if `to` exists.
    // SAFETY: valid NUL-terminated wide strings.
    let ok = unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), 0) };
    Some(if ok != 0 {
        Ok(())
    } else {
        let e = io::Error::last_os_error();
        if matches!(
            e.raw_os_error(),
            Some(ERROR_FILE_EXISTS | ERROR_ALREADY_EXISTS)
        ) {
            Err(io::ErrorKind::AlreadyExists.into())
        } else {
            Err(e)
        }
    })
}

#[cfg(not(any(
    target_os = "macos",
    windows,
    all(target_os = "linux", target_env = "gnu")
)))]
fn native_rename_noreplace(_from: &Path, _to: &Path) -> Option<io::Result<()>> {
    None
}

/// Do two existing paths name the same file (a case-only rename)?
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
            (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (fs::canonicalize(a), fs::canonicalize(b)) {
            (Ok(x), Ok(y)) => {
                x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase()
            }
            _ => false,
        }
    }
}
