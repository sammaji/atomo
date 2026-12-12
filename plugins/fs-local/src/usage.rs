//! Disk-usage scans of the local disk: a parallel walk by directory handles.
//!
//! Every directory is opened relative to its parent's handle with
//! `O_NOFOLLOW`, so the walk never follows a symlink and a confined caller
//! cannot be led out of the root it was allowed to scan (only the root
//! itself is resolved through the grants). The walk stays on the root's
//! device, counts hard-linked files once and sizes files by the space they
//! take on disk (allocated blocks), so sparse files and clones are not
//! overstated.

use std::collections::HashSet;
use std::ffi::CString;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};

use atomo_vfs::{Access, Confinement, EntryKind, Url, UsageScan, UsageTree, VfsError, VfsResult};
use parking_lot::Mutex;
use rayon::prelude::*;

use crate::confined::sys::{self, file_type, FileType};
use crate::confined::{locate, FinalLink};

/// Directories this close to the root fan out over the thread pool; deeper
/// ones are walked depth-first on the thread that reached them, which keeps
/// the number of open directory handles small.
const PARALLEL_DEPTH: usize = 4;

struct Walk<'a> {
    scan: &'a UsageScan,
    device: u64,
    per_entry: bool,
    /// `(device, inode)` of files with more than one link, counted once.
    linked: Mutex<HashSet<(u64, u64)>>,
}

#[allow(clippy::unnecessary_cast)] // field widths differ per platform
fn ids(st: &libc::stat) -> (u64, u64, u64) {
    (st.st_dev as u64, st.st_ino as u64, st.st_nlink as u64)
}

#[allow(clippy::unnecessary_cast)] // field widths differ per platform
fn allocated(st: &libc::stat) -> u64 {
    (st.st_blocks as u64).saturating_mul(512)
}

fn kind_of(ft: FileType) -> EntryKind {
    match ft {
        FileType::Dir => EntryKind::Directory,
        FileType::Symlink => EntryKind::Symlink,
        FileType::File => EntryKind::File,
        FileType::Other => EntryKind::Special,
    }
}

fn url_of(path: &Path) -> Option<Url> {
    Url::from_file_path(path).ok()
}

/// Scan the tree at `path` (`uri`), confined when `confinement` is set.
pub fn scan(
    confinement: Option<&dyn Confinement>,
    path: &Path,
    uri: &Url,
    scan: &UsageScan,
) -> VfsResult<UsageTree> {
    let err = |e| VfsError::from_io(e, uri);
    let (dir, st) = match confinement {
        Some(c) => {
            let l = locate(c, Access::Read, path, FinalLink::Follow)?;
            let st = l.stat().map_err(err)?;
            let dir = (file_type(&st) == FileType::Dir)
                .then(|| sys::open_subdir(l.fd(), &l.name))
                .transpose()
                .map_err(err)?;
            (dir, st)
        }
        None => {
            // The root may be a symlink the user opened: follow it there.
            let st = sys::stat_ambient(path).map_err(err)?;
            let dir = (file_type(&st) == FileType::Dir)
                .then(|| sys::open_dir_ambient(path))
                .transpose()
                .map_err(err)?;
            (dir, st)
        }
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Some(dir) = dir else {
        scan.progress.add(1, allocated(&st));
        return Ok(UsageTree::leaf(
            name,
            kind_of(file_type(&st)),
            allocated(&st),
        ));
    };
    scan.progress.add(1, 0);
    let walk = Walk {
        scan,
        device: ids(&st).0,
        per_entry: scan.filter.per_entry(),
        linked: Default::default(),
    };
    Ok(walk.dir(&dir, name, path.to_owned(), 0))
}

impl Walk<'_> {
    fn dir(&self, fd: &OwnedFd, name: String, path: PathBuf, depth: usize) -> UsageTree {
        let mut node = UsageTree::dir(name);
        if self.scan.cancel.is_cancelled() {
            return node;
        }
        let names = match sys::read_names(fd) {
            Ok(names) => names,
            Err(_) => {
                self.scan.progress.error();
                return node;
            }
        };
        let keep = depth < self.scan.depth;
        let mut subdirs: Vec<(CString, String, PathBuf)> = Vec::new();
        for raw in names {
            let st = match sys::fstatat(fd.as_raw_fd(), &raw) {
                Ok(st) => st,
                Err(_) => {
                    self.scan.progress.error();
                    continue;
                }
            };
            let name = sys::os_str(&raw).to_string_lossy().into_owned();
            let child = path.join(sys::os_str(&raw));
            let ft = file_type(&st);
            if ft == FileType::Dir {
                // Other volumes mounted inside are not this folder's usage.
                if ids(&st).0 != self.device {
                    continue;
                }
                if url_of(&child).is_some_and(|u| self.scan.filter.enter(&u)) {
                    subdirs.push((raw, name, child));
                }
                continue;
            }
            if self.per_entry && !url_of(&child).is_some_and(|u| self.scan.filter.admit(&u)) {
                continue;
            }
            let size = self.size_once(&st);
            self.scan.progress.add(1, size);
            node.absorb(UsageTree::leaf(name, kind_of(ft), size), keep);
        }
        let walk_one = |(raw, name, child): (CString, String, PathBuf)| {
            self.scan.progress.add(1, 0);
            match sys::open_subdir(fd.as_raw_fd(), &raw) {
                Ok(sub) => Some(self.dir(&sub, name, child, depth + 1)),
                Err(_) => {
                    self.scan.progress.error();
                    None
                }
            }
        };
        let children: Vec<UsageTree> = if depth < PARALLEL_DEPTH {
            subdirs.into_par_iter().filter_map(walk_one).collect()
        } else {
            subdirs.into_iter().filter_map(walk_one).collect()
        };
        for child in children {
            node.absorb(child, keep);
        }
        node
    }

    /// A file's bytes, or 0 if another link to it was already counted.
    fn size_once(&self, st: &libc::stat) -> u64 {
        let (dev, ino, links) = ids(st);
        if links > 1 && !self.linked.lock().insert((dev, ino)) {
            return 0;
        }
        allocated(st)
    }
}
