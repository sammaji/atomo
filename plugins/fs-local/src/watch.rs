//! Native watching with `notify` (FSEvents / inotify / ReadDirectoryChangesW):
//! one shared watcher per provider, non-recursive per directory.
//!
//! Events are mapped to the watched directory's direct children. Paths are
//! matched both as given and canonicalized (FSEvents reports real paths:
//! `/private/var/…` for `/var/…`). Each notify event is deduplicated by name;
//! storms are coalesced downstream (the listing re-stats in batches, or
//! re-lists past a threshold, and `vfs.changed` is coalesced by the router).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use atomo_vfs::{ChangeKind, ChangeSink, Url, VfsError, VfsResult, WatchGuard};
use notify::event::{EventKind, ModifyKind, RenameMode};
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};
use parking_lot::Mutex;

type Sinks = Arc<Mutex<HashMap<PathBuf, Vec<(u64, ChangeSink)>>>>;

#[derive(Default)]
pub struct Watching {
    watcher: Mutex<Option<RecommendedWatcher>>,
    sinks: Sinks,
    next: AtomicU64,
}

struct Registration {
    watching: Arc<Watching>,
    keys: Vec<PathBuf>,
    path: PathBuf,
    id: u64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut sinks = self.watching.sinks.lock();
        for k in &self.keys {
            if let Some(list) = sinks.get_mut(k) {
                list.retain(|(id, _)| *id != self.id);
                if list.is_empty() {
                    sinks.remove(k);
                }
            }
        }
        let still_used = sinks.contains_key(&self.path);
        drop(sinks);
        if !still_used {
            if let Some(w) = self.watching.watcher.lock().as_mut() {
                let _ = w.unwatch(&self.path);
            }
        }
    }
}

impl Watching {
    pub fn watch(
        self: &Arc<Self>,
        path: PathBuf,
        uri: &Url,
        sink: ChangeSink,
    ) -> VfsResult<WatchGuard> {
        let err = |e| VfsError::from_io(e, uri);
        let meta = std::fs::metadata(&path).map_err(err)?;
        if !meta.is_dir() {
            return Err(VfsError::NotADirectory(uri.to_string()));
        }
        let canonical = std::fs::canonicalize(&path).map_err(err)?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut keys = vec![path.clone()];
        if canonical != path {
            keys.push(canonical);
        }
        {
            let mut sinks = self.sinks.lock();
            for k in &keys {
                sinks.entry(k.clone()).or_default().push((id, sink.clone()));
            }
        }
        let registration = Registration {
            watching: self.clone(),
            keys,
            path: path.clone(),
            id,
        };
        let mut guard = self.watcher.lock();
        if guard.is_none() {
            let sinks = self.sinks.clone();
            let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                dispatch(&sinks, res)
            })
            .map_err(|e| VfsError::Io(format!("cannot start watching: {e}")))?;
            *guard = Some(watcher);
        }
        guard
            .as_mut()
            .expect("created above")
            .watch(&path, RecursiveMode::NonRecursive)
            .map_err(|e| notify_error(e, uri))?;
        Ok(Box::new(registration))
    }
}

fn notify_error(e: notify::Error, uri: &Url) -> VfsError {
    match e.kind {
        notify::ErrorKind::PathNotFound => VfsError::NotFound(uri.to_string()),
        notify::ErrorKind::MaxFilesWatch => {
            VfsError::Busy(format!("{uri}: too many watched directories"))
        }
        notify::ErrorKind::Io(io) => VfsError::from_io(io, uri),
        _ => VfsError::Io(format!("{uri}: {e}")),
    }
}

fn kind_of(kind: &EventKind, nth: usize, of: usize) -> Option<ChangeKind> {
    Some(match kind {
        EventKind::Create(_) => ChangeKind::Created,
        EventKind::Remove(_) => ChangeKind::Removed,
        EventKind::Modify(ModifyKind::Name(RenameMode::From)) => ChangeKind::Removed,
        EventKind::Modify(ModifyKind::Name(RenameMode::To)) => ChangeKind::Created,
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) if of == 2 => {
            if nth == 0 {
                ChangeKind::Removed
            } else {
                ChangeKind::Created
            }
        }
        EventKind::Access(_) => return None,
        _ => ChangeKind::Modified,
    })
}

fn dispatch(sinks: &Sinks, res: notify::Result<notify::Event>) {
    let sinks = sinks.lock();
    let rescan_all = || {
        for list in sinks.values() {
            for (_, s) in list {
                s.rescan();
            }
        }
    };
    let event = match res {
        Ok(e) => e,
        // Errors (e.g. inotify queue overflow) mean we may have missed events.
        Err(_) => return rescan_all(),
    };
    if event.need_rescan() {
        return rescan_all();
    }
    let n = event.paths.len();
    let mut seen: Vec<(&Path, &str)> = Vec::with_capacity(n);
    for (i, path) in event.paths.iter().enumerate() {
        let Some(kind) = kind_of(&event.kind, i, n) else {
            continue;
        };
        // The watched directory itself was removed or replaced.
        if let Some(list) = sinks.get(path.as_path()) {
            if matches!(kind, ChangeKind::Removed | ChangeKind::Created) {
                for (_, s) in list {
                    s.rescan();
                }
            }
        }
        let (Some(parent), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
        else {
            continue;
        };
        if seen.contains(&(parent, name)) {
            continue;
        }
        seen.push((parent, name));
        if let Some(list) = sinks.get(parent) {
            for (_, s) in list {
                s.changed(name, kind);
            }
        }
    }
}
