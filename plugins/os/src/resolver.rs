//! Whether an opener's application is installed, and how to launch it.
//! Lookups run on every context-menu open, so results are cached briefly.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::launch::{find_program, ResolvedApp};
use crate::platform::Platform;

/// How long a lookup (hit or miss) is trusted.
const CACHE_TTL: Duration = Duration::from_secs(300);

/// Resolves app references to something launchable, or `None` if not installed.
pub trait AppResolver: Send + Sync {
    fn resolve(&self, platform: Platform, app: &str) -> Option<ResolvedApp>;
}

/// Bundle ID (lowercase) → `.app` path.
#[cfg(target_os = "macos")]
type BundleIndex = HashMap<String, PathBuf>;

/// Looks on disk, with a TTL cache (this runs per context-menu open).
pub struct SystemResolver {
    cache: Mutex<HashMap<String, (Instant, Option<ResolvedApp>)>>,
    #[cfg(target_os = "macos")]
    bundles: Mutex<Option<(Instant, Arc<BundleIndex>)>>,
}

impl Default for SystemResolver {
    fn default() -> Self {
        SystemResolver {
            cache: Mutex::new(HashMap::new()),
            #[cfg(target_os = "macos")]
            bundles: Mutex::new(None),
        }
    }
}

impl AppResolver for SystemResolver {
    fn resolve(&self, platform: Platform, app: &str) -> Option<ResolvedApp> {
        if let Some((at, hit)) = self.cache.lock().get(app) {
            if at.elapsed() < CACHE_TTL {
                return hit.clone();
            }
        }
        let resolved = self.resolve_uncached(platform, app);
        self.cache
            .lock()
            .insert(app.to_owned(), (Instant::now(), resolved.clone()));
        resolved
    }
}

impl SystemResolver {
    fn resolve_uncached(&self, platform: Platform, app: &str) -> Option<ResolvedApp> {
        match platform {
            Platform::MacOs => {
                if app.starts_with('/') || app.ends_with(".app") {
                    let p = PathBuf::from(app);
                    return p.is_dir().then_some(ResolvedApp::AppPath(p));
                }
                self.bundle_installed(app)
                    .then(|| ResolvedApp::BundleId(app.to_owned()))
            }
            Platform::Linux if app.ends_with(".desktop") => {
                desktop_file(app, &desktop_dirs()).map(|file| ResolvedApp::Desktop {
                    id: app.to_owned(),
                    file,
                })
            }
            Platform::Linux | Platform::Windows => find_program(app).map(ResolvedApp::Binary),
        }
    }

    #[cfg(target_os = "macos")]
    fn bundle_installed(&self, id: &str) -> bool {
        let index = {
            let mut slot = self.bundles.lock();
            match &*slot {
                Some((at, idx)) if at.elapsed() < CACHE_TTL => idx.clone(),
                _ => {
                    let idx = Arc::new(scan_bundles());
                    *slot = Some((Instant::now(), idx.clone()));
                    idx
                }
            }
        };
        index.contains_key(&id.to_ascii_lowercase())
    }

    #[cfg(not(target_os = "macos"))]
    fn bundle_installed(&self, _id: &str) -> bool {
        false
    }
}

/// Bundle ID (lowercase) → app path for the standard application folders.
#[cfg(target_os = "macos")]
fn scan_bundles() -> BundleIndex {
    let mut roots = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/Applications/Utilities"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
    ];
    if let Some(home) = dirs::home_dir() {
        roots.push(home.join("Applications"));
    }
    let mut out = HashMap::new();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().is_none_or(|x| x != "app") {
                continue;
            }
            let id = plist::Value::from_file(path.join("Contents/Info.plist"))
                .ok()
                .and_then(|v| v.into_dictionary())
                .and_then(|d| {
                    d.get("CFBundleIdentifier")
                        .and_then(|v| v.as_string())
                        .map(str::to_owned)
                });
            if let Some(id) = id {
                out.entry(id.to_ascii_lowercase()).or_insert(path);
            }
        }
    }
    out
}

/// Where desktop entries live (XDG data dirs, plus Flatpak and Snap exports).
fn desktop_dirs() -> Vec<PathBuf> {
    let mut dirs_out = Vec::new();
    let home = dirs::home_dir();
    match std::env::var_os("XDG_DATA_HOME") {
        Some(d) if !d.is_empty() => dirs_out.push(PathBuf::from(d)),
        _ => dirs_out.extend(home.as_ref().map(|h| h.join(".local/share"))),
    }
    match std::env::var_os("XDG_DATA_DIRS") {
        Some(d) if !d.is_empty() => dirs_out.extend(std::env::split_paths(&d)),
        _ => dirs_out.extend(["/usr/local/share", "/usr/share"].map(PathBuf::from)),
    }
    dirs_out.extend(home.map(|h| h.join(".local/share/flatpak/exports/share")));
    dirs_out.push(PathBuf::from("/var/lib/flatpak/exports/share"));
    dirs_out.push(PathBuf::from("/var/lib/snapd/desktop"));
    dirs_out
        .into_iter()
        .map(|d| d.join("applications"))
        .collect()
}

/// Find a desktop file by ID. IDs never contain path separators.
fn desktop_file(id: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    if id.contains(['/', '\\']) || id.starts_with('.') {
        return None;
    }
    dirs.iter()
        .map(|d| d.join(id))
        .find(|p| Path::new(p).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_lookup() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("code.desktop"), "[Desktop Entry]").unwrap();
        let dirs = vec![PathBuf::from("/nonexistent"), dir.path().to_path_buf()];
        assert_eq!(
            desktop_file("code.desktop", &dirs),
            Some(dir.path().join("code.desktop"))
        );
        assert_eq!(desktop_file("../code.desktop", &dirs), None);
        assert_eq!(desktop_file("nope.desktop", &dirs), None);
    }

    #[test]
    fn resolver_caches_misses() {
        let r = SystemResolver::default();
        assert_eq!(
            r.resolve(Platform::Linux, "definitely-not-a-real-program-xyz"),
            None
        );
        assert!(r
            .cache
            .lock()
            .contains_key("definitely-not-a-real-program-xyz"));
        assert_eq!(r.resolve(Platform::MacOs, "/nonexistent/X.app"), None);
    }
}
