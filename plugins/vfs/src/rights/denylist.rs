//! The sensitive-path denylist: credentials are protected from every access,
//! persistence points (shell profiles, autostart folders, Atomo's own data)
//! from writes.

use std::path::{Component, Path, PathBuf};

use percent_encoding::percent_decode_str;
use url::Url;

use super::norm;
use crate::{uri, Access};

/// Why a location is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
    /// Secrets: keys, tokens, browser profiles, shell histories.
    Credentials,
    /// Places where a write makes code run later (shell profiles, git hooks,
    /// autostart entries, Atomo's own plugins and data).
    PersistencePoint,
}

impl Protection {
    pub fn as_str(self) -> &'static str {
        match self {
            Protection::Credentials => "credentials",
            Protection::PersistencePoint => "a persistence point",
        }
    }
}

impl std::fmt::Display for Protection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

fn components(p: &Path) -> Vec<String> {
    p.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(norm(&s.to_string_lossy())),
            Component::Prefix(p) => Some(norm(&p.as_os_str().to_string_lossy())),
            _ => None,
        })
        .collect()
}

fn starts_with(path: &[String], prefix: &[String]) -> bool {
    path.len() >= prefix.len() && path[..prefix.len()] == *prefix
}

/// One denylist rule.
#[derive(Debug, Clone)]
enum Rule {
    /// This path and everything under it.
    Under(Vec<String>),
    /// Any path component with this name (`.npmrc`, `.bash_history`).
    Named(String),
    /// These consecutive components anywhere (`.git/hooks`).
    Run(Vec<String>),
}

impl Rule {
    fn hits(&self, path: &[String]) -> bool {
        match self {
            Rule::Under(p) => starts_with(path, p),
            Rule::Named(n) => path.iter().any(|c| c == n),
            Rule::Run(run) => path.windows(run.len()).any(|w| w == run.as_slice()),
        }
    }

    /// `path` is a strict ancestor of the protected folder.
    fn under_ancestor(&self, path: &[String]) -> bool {
        matches!(self, Rule::Under(p) if p.len() > path.len() && starts_with(p, path))
    }
}

/// The sensitive-path denylist for this platform and user.
#[derive(Debug, Clone, Default)]
pub struct Denylist {
    /// Denied for every access.
    credentials: Vec<Rule>,
    /// Denied for writes and creation.
    persistence: Vec<Rule>,
}

impl Denylist {
    /// The denylist for `home`, plus Atomo's own directories (`own`: data,
    /// config, plugin packages), which are persistence points.
    pub fn new(home: Option<&Path>, own: &[PathBuf]) -> Denylist {
        let mut d = Denylist::default();
        let named = |n: &str| Rule::Named(norm(n));
        let mut cred = |r: Rule| d.credentials.push(r);
        for n in [
            ".git-credentials",
            ".npmrc",
            ".pypirc",
            ".netrc",
            ".bash_history",
            ".zsh_history",
            ".sh_history",
            ".history",
            ".python_history",
            ".node_repl_history",
            ".psql_history",
            ".mysql_history",
            ".sqlite_history",
            "ConsoleHost_history.txt",
        ] {
            cred(named(n));
        }
        let mut persist: Vec<Rule> = vec![
            Rule::Run(vec![norm(".git"), norm("hooks")]),
            named(".vscode"),
            named(".claude"),
        ];
        if cfg!(target_os = "macos") {
            for p in ["/Library/LaunchAgents", "/Library/LaunchDaemons"] {
                persist.push(Rule::Under(components(Path::new(p))));
            }
        }
        if cfg!(all(unix, not(target_os = "macos"))) {
            persist.push(Rule::Under(components(Path::new("/etc/xdg/autostart"))));
        }
        if let Some(home) = home {
            let under = |rel: &str| Rule::Under(components(&home.join(rel)));
            let mut creds = vec![
                ".ssh",
                ".gnupg",
                ".aws",
                ".azure",
                ".config/gcloud",
                ".config/gh",
                ".kube",
                ".docker/config.json",
                ".password-store",
                ".local/share/keyrings",
                ".local/share/fish/fish_history",
                ".electrum",
                ".bitcoin",
                ".ethereum",
                ".mozilla",
                ".config/google-chrome",
                ".config/chromium",
                ".config/BraveSoftware",
                ".config/microsoft-edge",
                ".config/Bitwarden",
                ".config/1Password",
            ];
            if cfg!(target_os = "macos") {
                creds.extend([
                    "Library/Keychains",
                    "Library/Cookies",
                    "Library/Safari",
                    "Library/Application Support/Google/Chrome",
                    "Library/Application Support/Firefox",
                    "Library/Application Support/BraveSoftware",
                    "Library/Application Support/Microsoft Edge",
                    "Library/Application Support/Arc",
                    "Library/Application Support/1Password",
                    "Library/Group Containers/2BUA8C4S2C.com.1password",
                    "Library/Application Support/Bitwarden",
                    "Library/Application Support/Exodus",
                ]);
            }
            if cfg!(windows) {
                creds.extend([
                    "AppData/Roaming/Microsoft/Credentials",
                    "AppData/Local/Microsoft/Credentials",
                    "AppData/Roaming/Microsoft/Protect",
                    "AppData/Local/Google/Chrome/User Data",
                    "AppData/Local/Microsoft/Edge/User Data",
                    "AppData/Local/BraveSoftware",
                    "AppData/Roaming/Mozilla",
                    "AppData/Roaming/Bitwarden",
                    "AppData/Roaming/Exodus",
                ]);
            }
            for c in creds {
                cred(under(c));
            }
            let mut p = vec![
                ".bashrc",
                ".bash_profile",
                ".bash_login",
                ".profile",
                ".zshrc",
                ".zprofile",
                ".zshenv",
                ".zlogin",
                ".config/fish/config.fish",
                ".config/autostart",
                ".config/systemd/user",
            ];
            if cfg!(target_os = "macos") {
                p.push("Library/LaunchAgents");
            }
            if cfg!(windows) {
                p.push("AppData/Roaming/Microsoft/Windows/Start Menu/Programs/Startup");
            }
            persist.extend(p.into_iter().map(under));
        }
        persist.extend(own.iter().map(|p| Rule::Under(components(p))));
        d.persistence = persist;
        d
    }

    /// The name rules (`.npmrc`, `.git/hooks`…) on a non-local URI's path,
    /// including the inside of containers.
    pub fn check_names(&self, access: Access, url: &Url) -> Option<Protection> {
        let mut path: Vec<String> = Vec::new();
        let mut at = Some(url.clone());
        while let Some(u) = at {
            let (outer, inner) = match uri::split_container(&u) {
                Some(c) => (Url::parse(c.outer).ok(), c.inner.to_owned()),
                None => (None, u.path().to_owned()),
            };
            let segs: Vec<String> = inner
                .split('/')
                .filter(|s| !s.is_empty())
                .map(|s| norm(&percent_decode_str(s).decode_utf8_lossy()))
                .collect();
            path.splice(0..0, segs);
            at = outer;
        }
        let by_name = |r: &&Rule| !matches!(r, Rule::Under(_));
        if self
            .credentials
            .iter()
            .filter(by_name)
            .any(|r| r.hits(&path))
        {
            return Some(Protection::Credentials);
        }
        let persistence = access != Access::Read
            && self
                .persistence
                .iter()
                .filter(by_name)
                .any(|r| r.hits(&path));
        persistence.then_some(Protection::PersistencePoint)
    }

    /// Why the local `path` is protected for `access`, if it is.
    pub fn check(&self, access: Access, path: &Path) -> Option<Protection> {
        let path = components(path);
        if self.credentials.iter().any(|r| r.hits(&path)) {
            return Some(Protection::Credentials);
        }
        if access != Access::Read && self.persistence.iter().any(|r| r.hits(&path)) {
            return Some(Protection::PersistencePoint);
        }
        // Moving or trashing an ancestor would carry a protected folder out
        // from under the list.
        if access == Access::Write {
            if self.credentials.iter().any(|r| r.under_ancestor(&path)) {
                return Some(Protection::Credentials);
            }
            if self.persistence.iter().any(|r| r.under_ancestor(&path)) {
                return Some(Protection::PersistencePoint);
            }
        }
        None
    }
}
