//! Paths and metadata: `file://` URIs ↔ paths, `Metadata` → [`Entry`], per-OS
//! hidden-file and placeholder rules, versions, volume properties.

use std::fs::{self, Metadata};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use atomo_vfs::{version_of, Entry, EntryKind, Url, VfsError, VfsResult};

/// The local path of a canonical `file://` URI.
///
/// Canonical URIs have no `.`/`..` segments; any `..` is still refused so
/// grant roots can be checked by prefix. Symlinks are not resolved here:
/// confined callers resolve them one by one from a granted root's handle.
pub fn to_path(uri: &Url) -> VfsResult<PathBuf> {
    if uri.scheme() != "file" {
        return Err(VfsError::InvalidUri(format!("{uri} is not a file:// URI")));
    }
    let path = uri
        .to_file_path()
        .map_err(|()| VfsError::InvalidUri(format!("{uri} is not a local path")))?;
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(VfsError::InvalidUri(format!("{uri} contains `..`")));
    }
    Ok(path)
}

pub fn ms(t: std::io::Result<SystemTime>) -> i64 {
    match t {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_millis() as i64,
            Err(e) => -(e.duration().as_millis() as i64),
        },
        Err(_) => 0,
    }
}

/// The entry for `path` (named `name`) from its `lstat` metadata.
pub fn entry_from(name: String, path: &Path, meta: &Metadata) -> Entry {
    let ft = meta.file_type();
    let kind = if ft.is_dir() {
        EntryKind::Directory
    } else if ft.is_symlink() {
        EntryKind::Symlink
    } else if ft.is_file() {
        EntryKind::File
    } else {
        EntryKind::Special
    };
    let hidden = name.starts_with('.') || os_hidden(meta);
    Entry {
        kind,
        size: if ft.is_dir() { 0 } else { meta.len() },
        size_unknown: false,
        modified_ms: ms(meta.modified()),
        created_ms: ms(meta.created()),
        version: version(meta),
        hidden,
        readonly: meta.permissions().readonly(),
        executable: ft.is_file() && executable(meta),
        placeholder: placeholder(meta),
        // One extra stat, for symlinks only (rare).
        link_to_dir: ft.is_symlink() && fs::metadata(path).is_ok_and(|m| m.is_dir()),
        name: name.into_boxed_str(),
    }
}

/// The entry for a raw `stat` (handle-relative I/O), equal to
/// what [`entry_from`] makes of the same file's `Metadata`. `link_to_dir`
/// comes from the caller, which resolves symlinks inside the grants only.
#[cfg(unix)]
pub fn entry_from_stat(name: String, st: &libc::stat, link_to_dir: bool) -> Entry {
    #[allow(clippy::unnecessary_cast)] // field widths differ per platform
    let (mode, size, mtime, mtime_nsec) = (
        st.st_mode as u32,
        st.st_size as u64,
        st.st_mtime as i64,
        st.st_mtime_nsec as i64,
    );
    let fmt = mode & libc::S_IFMT as u32;
    let kind = if fmt == libc::S_IFDIR as u32 {
        EntryKind::Directory
    } else if fmt == libc::S_IFLNK as u32 {
        EntryKind::Symlink
    } else if fmt == libc::S_IFREG as u32 {
        EntryKind::File
    } else {
        EntryKind::Special
    };
    let at = |secs: i64, nsec: i64| secs * 1000 + nsec / 1_000_000;
    #[cfg(target_os = "macos")]
    let (created_ms, flags) = (at(st.st_birthtime, st.st_birthtime_nsec), st.st_flags);
    #[cfg(not(target_os = "macos"))]
    let (created_ms, flags) = (0i64, 0u32);
    const UF_HIDDEN: u32 = 0x8000;
    const SF_DATALESS: u32 = 0x4000_0000;
    let mac = cfg!(target_os = "macos");
    #[allow(clippy::unnecessary_cast)] // field widths differ per platform
    let version = version_of(&[
        st.st_dev as u64,
        st.st_ino as u64,
        size,
        mtime as u64,
        mtime_nsec as u64,
    ]);
    Entry {
        kind,
        size: if kind == EntryKind::Directory {
            0
        } else {
            size
        },
        size_unknown: false,
        modified_ms: at(mtime, mtime_nsec),
        created_ms,
        version,
        hidden: name.starts_with('.') || (mac && flags & UF_HIDDEN != 0),
        readonly: mode & 0o222 == 0,
        executable: kind == EntryKind::File && mode & 0o111 != 0,
        placeholder: mac && flags & SF_DATALESS != 0,
        link_to_dir: kind == EntryKind::Symlink && link_to_dir,
        name: name.into_boxed_str(),
    }
}

/// `lstat` + [`entry_from`], named after the path's last component.
pub fn stat_path(path: &Path, context: &Url) -> VfsResult<Entry> {
    let meta = fs::symlink_metadata(path).map_err(|e| VfsError::from_io(e, context))?;
    Ok(entry_from(file_name(path), path, &meta))
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(unix)]
fn version(meta: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    version_of(&[
        meta.dev(),
        meta.ino(),
        meta.size(),
        meta.mtime() as u64,
        meta.mtime_nsec() as u64,
    ])
}

#[cfg(windows)]
fn version(meta: &Metadata) -> u64 {
    use std::os::windows::fs::MetadataExt;
    // No stable file index on Windows yet: size + write time + creation time.
    version_of(&[
        meta.file_size(),
        meta.last_write_time(),
        meta.creation_time(),
    ])
}

#[cfg(not(any(unix, windows)))]
fn version(meta: &Metadata) -> u64 {
    version_of(&[meta.len(), ms(meta.modified()) as u64])
}

#[cfg(unix)]
fn executable(meta: &Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_meta: &Metadata) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn os_hidden(meta: &Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const UF_HIDDEN: u32 = 0x8000;
    meta.st_flags() & UF_HIDDEN != 0
}

#[cfg(windows)]
fn os_hidden(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
}

#[cfg(not(any(target_os = "macos", windows)))]
fn os_hidden(_meta: &Metadata) -> bool {
    false
}

/// iCloud / File Provider "dataless" files (macOS) and cloud placeholders
/// (Windows Cloud Files, offline files).
#[cfg(target_os = "macos")]
fn placeholder(meta: &Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    meta.st_flags() & SF_DATALESS != 0
}

#[cfg(windows)]
fn placeholder(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    meta.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

#[cfg(not(any(target_os = "macos", windows)))]
fn placeholder(_meta: &Metadata) -> bool {
    false
}

/// The nearest existing ancestor (volume properties need a real path).
#[cfg(unix)]
fn existing_ancestor(path: &Path) -> Option<&Path> {
    path.ancestors().find(|p| fs::symlink_metadata(p).is_ok())
}

/// Is the volume holding `path` case-insensitive?
#[cfg(target_os = "macos")]
pub fn case_insensitive(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Some(at) = existing_ancestor(path) else {
        return true;
    };
    let Ok(c) = CString::new(at.as_os_str().as_bytes()) else {
        return true;
    };
    // SAFETY: a valid NUL-terminated path; pathconf only reads it.
    let r = unsafe { libc::pathconf(c.as_ptr(), libc::_PC_CASE_SENSITIVE) };
    // 1: case-sensitive, 0: insensitive, -1: unknown (assume the default, insensitive).
    r != 1
}

#[cfg(windows)]
pub fn case_insensitive(_path: &Path) -> bool {
    // Per-directory case sensitivity (WSL) is rare; assume the NTFS default.
    true
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn case_insensitive(_path: &Path) -> bool {
    // ext4 casefold directories and vfat mounts are not detected yet.
    false
}

/// Free space via `statvfs`.
#[cfg(unix)]
pub fn disk_usage(path: &Path) -> std::io::Result<atomo_vfs::DiskUsage> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let at = existing_ancestor(path).unwrap_or(path);
    let c = CString::new(at.as_os_str().as_bytes())?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: valid path and a properly sized out-parameter.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    #[allow(clippy::unnecessary_cast)] // field widths differ per platform
    let (frsize, blocks, avail) = (s.f_frsize as u64, s.f_blocks as u64, s.f_bavail as u64);
    Ok(atomo_vfs::DiskUsage {
        total: blocks * frsize,
        available: avail * frsize,
    })
}

#[cfg(not(unix))]
pub fn disk_usage(_path: &Path) -> std::io::Result<atomo_vfs::DiskUsage> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "free space is not implemented on this platform",
    ))
}
