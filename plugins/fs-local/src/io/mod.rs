//! Blocking path-based file operations for unconfined callers: atomic
//! writes, no-clobber renames, copies and cancellable recursive deletes.

mod reader;
mod rename;
mod tree;
mod writer;

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use atomo_vfs::{Url, VfsError, VfsResult};

pub use reader::LocalReader;
pub use rename::{rename, rename_noreplace};
pub use tree::{cancelled_or, copy, delete};
pub use writer::LocalWriter;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A fresh hidden temp file name, short whatever the target's name length.
pub fn temp_name(tag: &str) -> String {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!(".atomo-{tag}{:x}-{n:x}.tmp", std::process::id())
}

/// A fresh hidden temp path next to `target`: the same directory keeps the
/// final rename atomic and on the same volume.
pub fn temp_path(target: &Path) -> PathBuf {
    target
        .parent()
        .unwrap_or(Path::new("/"))
        .join(temp_name(""))
}

/// The parent of `path` must exist and be a directory.
pub fn check_parent(path: &Path, uri: &Url) -> VfsResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| VfsError::PermissionDenied(format!("{uri} is the root of a volume")))?;
    match fs::metadata(parent) {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(VfsError::NotADirectory(uri.to_string())),
        Err(e) => Err(VfsError::from_io(e, uri)),
    }
}

/// Take the open file out of a reader's or writer's slot. The slot is empty
/// only after an earlier call failed mid-way (its blocking task panicked).
pub fn take_file(slot: &mut Option<File>, uri: &Url) -> VfsResult<File> {
    slot.take().ok_or_else(|| {
        VfsError::Io(format!(
            "{uri}: the file can no longer be used after an earlier failure"
        ))
    })
}

/// Run blocking `f` on the file in `slot` off the async runtime, then put
/// the file back.
pub async fn on_file<T: Send + 'static>(
    slot: &mut Option<File>,
    uri: &Url,
    f: impl FnOnce(&mut File) -> std::io::Result<T> + Send + 'static,
) -> VfsResult<T> {
    let mut file = take_file(slot, uri)?;
    let (file, result) = tokio::task::spawn_blocking(move || {
        let r = f(&mut file);
        (file, r)
    })
    .await
    .map_err(|e| VfsError::Io(format!("{uri}: {e}")))?;
    *slot = Some(file);
    result.map_err(|e| VfsError::from_io(e, uri))
}
