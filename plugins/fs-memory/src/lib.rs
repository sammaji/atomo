//! `atomo.fs-memory`: the `mem://` provider, a complete in-memory file system.
//! It has every capability (watch, trash/restore, server-side copy), so other
//! plugins test against it: the operations engine runs copy, move and undo
//! across `mem://` and `file://`.
//!
//! ```ignore
//! let vfs = Arc::new(Vfs::new());
//! let mem = MemFs::new();
//! vfs.register(Arc::new(mem.clone()));
//! let photo = mem.seed_file("/photos/a.jpg", b"...");   // mem:///photos/a.jpg
//! mem.fail_next("/photos/a.jpg", VfsError::Busy("locked".into()));
//! ```
//!
//! Semantics follow POSIX where it matters to callers: case-sensitive,
//! byte-exact names, `rename` replaces files and empty directories,
//! entries marked read-only refuse modification with `permission-denied`.
//! Every mutation, through the router or a `seed_*` helper, notifies watchers.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use atomo_kernel::{ActivationContext, KernelResult, NativePlugin};
use atomo_vfs::{Url, Vfs, VfsError};
use parking_lot::Mutex;

mod io;
mod provider;
mod tree;

use tree::{lookup, lookup_mut, split, Kind, Node, State};

/// Nominal volume size reported by `disk_usage`.
pub const CAPACITY: u64 = 1 << 40;

/// The in-memory provider. Cheap to clone; clones share the same tree.
#[derive(Clone)]
pub struct MemFs {
    scheme: &'static str,
    state: Arc<Mutex<State>>,
    counter: Arc<AtomicU64>,
}

impl Default for MemFs {
    fn default() -> Self {
        Self::new()
    }
}

impl MemFs {
    /// An empty `mem://` file system.
    pub fn new() -> Self {
        Self::with_scheme("mem")
    }

    /// The same provider under another scheme, e.g. to have two independent
    /// in-memory volumes in one router (cross-provider tests).
    pub fn with_scheme(scheme: &'static str) -> Self {
        let counter = Arc::new(AtomicU64::new(1));
        let root = Node::new(
            Kind::Dir(BTreeMap::new()),
            counter.fetch_add(1, Ordering::Relaxed),
        );
        Self {
            scheme,
            state: Arc::new(Mutex::new(State::new(root))),
            counter,
        }
    }

    /// The canonical URI of `path` (`/a/b` → `mem:///a/b`).
    pub fn uri(&self, path: &str) -> Url {
        let raw = format!(
            "{}://{}",
            self.scheme,
            if path.starts_with('/') { "" } else { "/" }
        );
        atomo_vfs::uri::canonicalize(&(raw + path)).expect("valid mem path")
    }

    /// Create (or replace) a file, creating missing parent directories.
    pub fn seed_file(&self, path: &str, content: impl Into<Vec<u8>>) -> Url {
        let node = self.node(Kind::File(Arc::new(content.into())));
        self.seed(path, node)
    }

    /// Create a directory and its missing parents (existing ones are kept).
    pub fn seed_dir(&self, path: &str) -> Url {
        let p = split(path);
        let notes = {
            let mut st = self.state.lock();
            let mut notes = Vec::new();
            self.mkdirs(&mut st, &p, &mut notes);
            notes
        };
        self.notify(notes);
        self.uri(path)
    }

    pub fn seed_symlink(&self, path: &str, target: &str) -> Url {
        let node = self.node(Kind::Symlink(target.into()));
        self.seed(path, node)
    }

    /// A file's content, for assertions.
    pub fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        match lookup(&self.state.lock(), &split(path)).ok()?.kind {
            Kind::File(ref data) => Some(data.to_vec()),
            _ => None,
        }
    }

    pub fn exists(&self, path: &str) -> bool {
        lookup(&self.state.lock(), &split(path)).is_ok()
    }

    /// Sorted child names of a directory, for assertions.
    pub fn children(&self, path: &str) -> Vec<String> {
        match lookup(&self.state.lock(), &split(path)) {
            Ok(Node {
                kind: Kind::Dir(c), ..
            }) => c.keys().cloned().collect(),
            _ => vec![],
        }
    }

    /// Mark an entry read-only: writes, renames and deletes of it (and
    /// creating entries inside a read-only directory) fail `permission-denied`.
    pub fn set_readonly(&self, path: &str, readonly: bool) {
        if let Ok(n) = lookup_mut(&mut self.state.lock(), &split(path)) {
            n.readonly = readonly;
        }
    }

    /// Report `path`'s size as unknown until read, for testing consumers
    /// that must not trust `Entry::size` then.
    pub fn set_size_unknown(&self, path: &str, unknown: bool) {
        if let Ok(n) = lookup_mut(&mut self.state.lock(), &split(path)) {
            n.size_unknown = unknown;
        }
    }

    /// The next operation touching `path` (as source or target) fails with
    /// `error`, once. For testing error handling (ops engine, retries).
    pub fn fail_next(&self, path: &str, error: VfsError) {
        self.state.lock().faults.push((split(path), error));
    }

    /// Items currently in this file system's trash.
    pub fn trash_len(&self) -> usize {
        self.state.lock().trash.len()
    }

    /// Directories with an active native watch.
    pub fn watched(&self) -> usize {
        self.state.lock().watchers.len()
    }
}

pub struct FsMemoryPlugin;

impl NativePlugin for FsMemoryPlugin {
    fn manifest(&self) -> &'static str {
        include_str!("../atomo-plugin.json")
    }

    fn activate(&self, ctx: &mut ActivationContext<'_>) -> KernelResult<()> {
        let mem = MemFs::new();
        ctx.service::<Vfs>()?.register(Arc::new(mem.clone()));
        // Other plugins (and tests driving a whole kernel) can seed it.
        ctx.provide(Arc::new(mem));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
