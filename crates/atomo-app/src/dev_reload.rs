//! Dev hot reload: when the app runs with `--dev-plugins`, every plugin loaded
//! from those folders is watched and restarted with [`Kernel::reload_plugin`]
//! when its build outputs change (the manifest, `backend/*.wasm` or
//! `frontend/*.js`). Rebuilding from sources is the plugin's own build's job.
//!
//! - Events are debounced per plugin (a quiet period of [`QUIET`]): builds
//!   write files in several steps.
//! - A file whose content did not change (a `touch`, an identical rebuild)
//!   triggers nothing.
//! - The kernel emits `plugin.reloaded {id, reason: "dev"}`; the shell restarts
//!   the plugin's frontend half with the fresh bundle.
//!
//! Log lines on stdout (stable, so scripts can wait for them):
//!
//! ```text
//! [atomo] dev: watching <id> at <dir>
//! [atomo] dev: reloading <id> (<changed paths>)
//! [atomo] dev: reloaded <id> in <ms> ms (state <state>)
//! [atomo] dev: reload of <id> failed: <error>
//! [atomo] dev: frontend <id> <state>[: <error>]
//! ```

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use atomo_kernel::{Kernel, Tier};
use notify::{EventKind, RecursiveMode, Watcher};
use serde_json::Value;

/// Quiet period before a burst of writes counts as one change.
pub const QUIET: Duration = Duration::from_millis(250);

/// Dev plugin IDs, for frontend state logging (set once dev mode starts).
static DEV_IDS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

/// One watched package.
struct Package {
    id: String,
    dir: PathBuf,
    /// Content hash of every relevant file (missing files are absent).
    hashes: HashMap<PathBuf, u64>,
    pending: BTreeSet<PathBuf>,
    last_event: Option<Instant>,
}

/// Whether `path` (inside `dir`) is a reload trigger: the manifest,
/// `backend/*.wasm` or `frontend/*.js`.
pub fn relevant(dir: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(dir) else {
        return false;
    };
    let parts: Vec<_> = rel.components().map(|c| c.as_os_str()).collect();
    let ext = |e: &str| path.extension().is_some_and(|x| x == e);
    match parts.as_slice() {
        [name] => *name == "atomo-plugin.json",
        [sub, _] => (*sub == "backend" && ext("wasm")) || (*sub == "frontend" && ext("js")),
        _ => false,
    }
}

fn hash_file(path: &Path) -> Option<u64> {
    let bytes = std::fs::read(path).ok()?;
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    Some(h.finish())
}

/// The relevant files currently in a package.
fn scan(dir: &Path) -> HashMap<PathBuf, u64> {
    let mut out = HashMap::new();
    let mut files = vec![dir.join("atomo-plugin.json")];
    for sub in ["backend", "frontend"] {
        if let Ok(it) = std::fs::read_dir(dir.join(sub)) {
            files.extend(it.filter_map(Result::ok).map(|e| e.path()));
        }
    }
    for f in files {
        if relevant(dir, &f) {
            if let Some(h) = hash_file(&f) {
                out.insert(f, h);
            }
        }
    }
    out
}

impl Package {
    /// Paths among `pending` whose content actually changed (and records the new hashes).
    fn take_changes(&mut self) -> Vec<PathBuf> {
        let mut changed = Vec::new();
        for p in std::mem::take(&mut self.pending) {
            let now = hash_file(&p);
            let before = self.hashes.get(&p).copied();
            if now != before {
                match now {
                    Some(h) => self.hashes.insert(p.clone(), h),
                    None => self.hashes.remove(&p),
                };
                changed.push(p);
            }
        }
        changed
    }
}

/// Log frontend state reports (`plugins.reportFrontendState` as relayed by
/// `kernel_call`): failures of any plugin always, every state in dev mode.
pub fn on_call(method: &str, params: &Value) {
    if method != "plugins.reportFrontendState" {
        return;
    }
    let Some(id) = params.get("id").and_then(Value::as_str) else {
        return;
    };
    let state = params.get("state").and_then(Value::as_str).unwrap_or("?");
    // In dev mode every plugin's frontend states are logged, to debug how
    // dev plugins interact with the first-party ones.
    let dev = DEV_IDS.get().is_some();
    if !dev && state != "failed" {
        return;
    }
    match params.get("error").and_then(Value::as_str) {
        Some(e) if !e.is_empty() => println!("[atomo] dev: frontend {id} {state}: {e}"),
        _ => println!("[atomo] dev: frontend {id} {state}"),
    }
}

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned())
}

/// Watch every dev-tier plugin loaded from disk and reload it on change.
/// Runs on its own thread for the life of the app.
pub fn start(kernel: Kernel) {
    let mut packages: Vec<Package> = kernel
        .registry()
        .plugins
        .iter()
        .filter(|p| p.tier == Tier::Dev)
        .filter_map(|p| {
            let dir = canonical(&kernel.plugin_dir(&p.id)?);
            Some(Package {
                id: p.id.clone(),
                hashes: scan(&dir),
                dir,
                pending: BTreeSet::new(),
                last_event: None,
            })
        })
        .collect();
    let _ = DEV_IDS.set(Mutex::new(packages.iter().map(|p| p.id.clone()).collect()));
    if packages.is_empty() {
        return;
    }
    let (tx, rx) = mpsc::channel();
    let mut watcher = match notify::recommended_watcher(tx) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("[atomo] dev: cannot watch plugin folders: {e}");
            return;
        }
    };
    let mut watched: HashSet<PathBuf> = HashSet::new();
    let mut watch = move |w: &mut notify::RecommendedWatcher, dir: PathBuf| {
        if dir.is_dir() && !watched.contains(&dir) {
            match w.watch(&dir, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    watched.insert(dir);
                }
                Err(e) => eprintln!("[atomo] dev: cannot watch {}: {e}", dir.display()),
            }
        }
    };
    for p in &packages {
        watch(&mut watcher, p.dir.clone());
        watch(&mut watcher, p.dir.join("backend"));
        watch(&mut watcher, p.dir.join("frontend"));
        println!("[atomo] dev: watching {} at {}", p.id, p.dir.display());
    }
    std::thread::Builder::new()
        .name("atomo-dev-reload".into())
        .spawn(move || loop {
            match rx.recv_timeout(QUIET / 2) {
                Ok(Ok(event)) => {
                    if matches!(event.kind, EventKind::Access(_)) {
                        continue;
                    }
                    for path in event.paths {
                        let path = canonical(&path);
                        for p in packages.iter_mut() {
                            // `backend/` or `frontend/` created after start: watch it.
                            if path.parent() == Some(p.dir.as_path()) && path.is_dir() {
                                watch(&mut watcher, path.clone());
                                // Files written before the watch existed.
                                for f in scan(&p.dir).into_keys() {
                                    if f.starts_with(&path) {
                                        p.pending.insert(f);
                                        p.last_event = Some(Instant::now());
                                    }
                                }
                            }
                            if relevant(&p.dir, &path) {
                                p.pending.insert(path.clone());
                                p.last_event = Some(Instant::now());
                            }
                        }
                    }
                }
                Ok(Err(e)) => eprintln!("[atomo] dev: watch error: {e}"),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            for p in packages.iter_mut() {
                if p.last_event.is_some_and(|t| t.elapsed() >= QUIET) {
                    p.last_event = None;
                    let changed = p.take_changes();
                    if !changed.is_empty() {
                        reload(&kernel, p, &changed);
                    }
                }
            }
        })
        .expect("dev reload thread");
}

fn reload(kernel: &Kernel, p: &mut Package, changed: &[PathBuf]) {
    let names: Vec<String> = changed
        .iter()
        .map(|c| {
            c.strip_prefix(&p.dir)
                .unwrap_or(c)
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    println!("[atomo] dev: reloading {} ({})", p.id, names.join(", "));
    let started = Instant::now();
    let _rt = kernel.runtime().enter();
    if let Err(e) = kernel.reload_plugin(&p.id) {
        println!("[atomo] dev: reload of {} failed: {}", p.id, e.message);
        return;
    }
    // A manifest edit may have changed the ID: follow the package directory.
    let now = kernel
        .registry()
        .plugins
        .iter()
        .find(|q| {
            kernel
                .plugin_dir(&q.id)
                .is_some_and(|d| canonical(&d) == p.dir)
        })
        .map(|q| q.id.clone());
    match now {
        Some(id) if id != p.id => {
            println!("[atomo] dev: {} is now {id}", p.id);
            if let Some(ids) = DEV_IDS.get() {
                ids.lock().unwrap().insert(id.clone());
            }
            p.id = id;
        }
        Some(_) => {}
        None => {
            println!(
                "[atomo] dev: {} is no longer loaded from {}",
                p.id,
                p.dir.display()
            );
            return;
        }
    }
    let registry = kernel.registry();
    let info = registry.plugins.iter().find(|q| q.id == p.id);
    let state = kernel
        .plugin_state(&p.id)
        .or(info.map(|i| i.state))
        .map_or_else(|| "unknown".into(), |s| format!("{s:?}").to_lowercase());
    println!(
        "[atomo] dev: reloaded {} in {:.0} ms (state {state})",
        p.id,
        started.elapsed().as_secs_f64() * 1000.0
    );
    if let Some(error) = info.and_then(|i| i.error.as_deref()) {
        println!("[atomo] dev: {} error: {error}", p.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_outputs_trigger_reloads() {
        let d = Path::new("/p");
        assert!(relevant(d, Path::new("/p/atomo-plugin.json")));
        assert!(relevant(d, Path::new("/p/backend/x.wasm")));
        assert!(relevant(d, Path::new("/p/frontend/index.js")));
        assert!(!relevant(d, Path::new("/p/frontend/index.js.map")));
        assert!(!relevant(d, Path::new("/p/src/index.tsx")));
        assert!(!relevant(d, Path::new("/p/guest/target/x.wasm")));
        assert!(!relevant(d, Path::new("/p/backend/x.wasm.tmp")));
        assert!(!relevant(d, Path::new("/q/atomo-plugin.json")));
    }

    #[test]
    fn unchanged_content_is_not_a_change() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonical(dir.path());
        std::fs::create_dir(root.join("frontend")).unwrap();
        let js = root.join("frontend/index.js");
        std::fs::write(&js, "a").unwrap();
        let mut p = Package {
            id: "dev.x".into(),
            hashes: scan(&root),
            dir: root.clone(),
            pending: BTreeSet::new(),
            last_event: None,
        };
        p.pending.insert(js.clone());
        assert!(p.take_changes().is_empty(), "touch only");
        std::fs::write(&js, "b").unwrap();
        p.pending.insert(js.clone());
        assert_eq!(p.take_changes(), vec![js.clone()]);
        std::fs::remove_file(&js).unwrap();
        p.pending.insert(js.clone());
        assert_eq!(p.take_changes(), vec![js]);
    }
}
