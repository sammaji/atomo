//! Where bare program names are looked up: a `PATH` the plugin cannot
//! influence.
//!
//! The search path is fixed when the plugin activates, from the app's own
//! `PATH` plus the platform's usual program folders. Entries that a plugin
//! or another user could plant a program in are dropped: relative entries
//! (they would depend on the working directory), world-writable folders,
//! and Atomo's own plugin and data folders.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Program folders searched after the app's `PATH` (GUI apps often start
/// with a minimal one).
#[cfg(target_os = "macos")]
const PLATFORM_DIRS: &[&str] = &[
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/sbin",
];
#[cfg(all(unix, not(target_os = "macos")))]
const PLATFORM_DIRS: &[&str] = &["/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"];
#[cfg(not(unix))]
const PLATFORM_DIRS: &[&str] = &[];

/// The trusted search path.
#[derive(Debug, Clone)]
pub struct SearchPath {
    dirs: Vec<PathBuf>,
}

impl SearchPath {
    /// From `path` (the app's `PATH`) and the platform's program folders,
    /// without untrustworthy entries or anything under `excluded`.
    pub fn new(path: Option<OsString>, excluded: &[PathBuf]) -> SearchPath {
        let from_env = path
            .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
            .unwrap_or_default();
        let mut dirs: Vec<PathBuf> = Vec::new();
        for dir in from_env
            .into_iter()
            .chain(PLATFORM_DIRS.iter().map(PathBuf::from))
        {
            if dirs.contains(&dir) || !trusted_dir(&dir) {
                continue;
            }
            if excluded.iter().any(|x| dir.starts_with(x)) {
                continue;
            }
            dirs.push(dir);
        }
        SearchPath { dirs }
    }

    /// The app's environment.
    pub fn from_env(excluded: &[PathBuf]) -> SearchPath {
        Self::new(std::env::var_os("PATH"), excluded)
    }

    pub fn dirs(&self) -> &[PathBuf] {
        &self.dirs
    }

    /// The value of `PATH` for programs started with it.
    pub fn joined(&self) -> OsString {
        std::env::join_paths(&self.dirs).unwrap_or_default()
    }

    /// The first executable file called `name` in the search path.
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        self.dirs.iter().find_map(|dir| {
            candidates(name)
                .into_iter()
                .map(|n| dir.join(n))
                .find(|p| is_executable(p))
        })
    }
}

/// Absolute, an existing directory, and not writable by everyone.
fn trusted_dir(dir: &Path) -> bool {
    if !dir.is_absolute() {
        return false;
    }
    match std::fs::metadata(dir) {
        Ok(m) if m.is_dir() => !world_writable(&m),
        _ => false,
    }
}

#[cfg(unix)]
fn world_writable(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o002 != 0
}

#[cfg(not(unix))]
fn world_writable(_m: &std::fs::Metadata) -> bool {
    false
}

/// Windows runs `name.exe` for `name`; batch files are never candidates (they
/// would run through the command interpreter).
fn candidates(name: &str) -> Vec<String> {
    if cfg!(windows) && !name.contains('.') {
        vec![format!("{name}.exe"), format!("{name}.com")]
    } else {
        vec![name.to_owned()]
    }
}

/// A regular file the user may execute (following symlinks: `/usr/bin/x`
/// is often a link into a package folder).
pub fn is_executable(path: &Path) -> bool {
    let Ok(m) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.is_file() && m.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        m.is_file()
    }
}
