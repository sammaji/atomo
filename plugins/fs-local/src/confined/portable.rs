//! Best effort where there is no `openat`: lexical containment, then the
//! canonicalized nearest existing ancestor must stay inside a canonicalized
//! root (symlinks and junctions resolved). Path-based I/O follows, so a
//! window remains between the check and the use.

use std::fs;
use std::path::{Path, PathBuf};

use atomo_vfs::{
    Access, BatchSender, Confinement, Entry, FileWriter, Url, VfsError, VfsResult, WriteMode,
};
use tokio_util::sync::CancellationToken;

use super::{denied, pick_root, target_access, write_access, FinalLink};
use crate::io::{self, LocalReader, LocalWriter};
use crate::meta::stat_path;

fn check(c: &dyn Confinement, access: Access, path: &Path) -> VfsResult<()> {
    let (root, _) = pick_root(c, access, path)?;
    let real_root = fs::canonicalize(&root).unwrap_or(root);
    let lower = |p: &Path| p.to_string_lossy().to_lowercase();
    let root_s = lower(&real_root);
    let mut at: Option<&Path> = Some(path);
    while let Some(p) = at {
        if let Ok(real) = fs::canonicalize(p) {
            let r = lower(&real);
            let inside =
                r == root_s || r.starts_with(&format!("{}\\", root_s.trim_end_matches('\\')));
            return if inside { Ok(()) } else { Err(denied(c, path)) };
        }
        at = p.parent();
    }
    Err(denied(c, path))
}

pub fn stat(c: &dyn Confinement, path: &Path, uri: &Url) -> VfsResult<Entry> {
    check(c, Access::Read, path)?;
    stat_path(path, uri)
}

pub fn read_link(c: &dyn Confinement, path: &Path, uri: &Url) -> VfsResult<String> {
    check(c, Access::Read, path)?;
    fs::read_link(path)
        .map(|t| t.to_string_lossy().into_owned())
        .map_err(|e| VfsError::from_io(e, uri))
}

pub fn open_reader(c: &dyn Confinement, path: &Path, uri: &Url) -> VfsResult<LocalReader> {
    check(c, Access::Read, path)?;
    LocalReader::open(path, uri)
}

pub fn list(
    c: &dyn Confinement,
    path: &Path,
    uri: &Url,
    tx: &BatchSender,
    cancel: &CancellationToken,
) -> VfsResult<()> {
    check(c, Access::Read, path)?;
    crate::list::list_dir(path, uri, tx, cancel)
}

pub fn open_writer(
    c: &dyn Confinement,
    path: &Path,
    uri: &Url,
    mode: WriteMode,
) -> VfsResult<Box<dyn FileWriter>> {
    check(c, write_access(mode), path)?;
    Ok(Box::new(LocalWriter::open(path, uri, mode)?))
}

pub fn create_dir(c: &dyn Confinement, path: &Path, uri: &Url) -> VfsResult<Entry> {
    check(c, Access::Create, path)?;
    io::check_parent(path, uri)?;
    fs::create_dir(path).map_err(|e| VfsError::from_io(e, uri))?;
    stat_path(path, uri)
}

pub fn rename(
    c: &dyn Confinement,
    from: &Path,
    to: &Path,
    overwrite: bool,
    to_uri: &Url,
) -> VfsResult<Entry> {
    check(c, Access::Write, from)?;
    check(c, target_access(overwrite), to)?;
    io::rename(from, to, overwrite, to_uri)?;
    stat_path(to, to_uri)
}

pub fn delete(
    c: &dyn Confinement,
    path: &Path,
    recursive: bool,
    cancel: &CancellationToken,
    uri: &Url,
) -> VfsResult<()> {
    check(c, Access::Write, path)?;
    io::delete(path, recursive, cancel, uri)
}

pub fn real_path(
    c: &dyn Confinement,
    access: Access,
    path: &Path,
    _last: FinalLink,
) -> VfsResult<PathBuf> {
    check(c, access, path)?;
    Ok(path.to_owned())
}

pub fn watch_path(c: &dyn Confinement, path: &Path) -> VfsResult<PathBuf> {
    check(c, Access::Read, path)?;
    Ok(path.to_owned())
}
