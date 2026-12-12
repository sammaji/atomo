//! The file-system rights `fs.read`, `fs.write` and `fs.create`, and their
//! scope semantics for the kernel's capability broker.
//!
//! - **Resources** are canonical URIs ([`crate::uri`]); scopes compare with
//!   [`Vfs::key`] (NFC, case-folded on case-insensitive volumes). A tree scope
//!   covers the URI and everything under it, including the inside of
//!   containers (`zip:file:///granted/a.zip!/x` is under `file:///granted`).
//! - **Patterns** (manifest `paths`): absolute paths, `~/…`, `file://` URIs or
//!   globs (`~/Documents/**/*.md`). A glob never matches a hidden file or
//!   folder below its literal base unless the pattern itself names a dot
//!   segment.
//! - **`fs.write` implies `fs.create`** (create new entries, never replace).
//! - **The sensitive-path denylist** ([`Denylist`]): credentials for every
//!   right, persistence points for `fs.write`/`fs.create`, resolved against
//!   the real home directory. Writing (moving, trashing) an *ancestor* of a
//!   denylisted folder is denied too, so a rename cannot carry `~/.ssh` out
//!   from under the list.
//! - **Intent access**: `selection:read` → `fs.read` on each selected tree;
//!   `selection:write` adds `fs.write`; `selection:create-siblings` grants
//!   `fs.create` in the selection's parent; `picked:*`, `dropped:read`,
//!   `opened:*` likewise over what the user handed over; `location:*` over
//!   the folder the user is in (recursively).
//! - **`vfs.changed`** is narrowed for untrusted subscribers to directories
//!   they may read.

use std::path::PathBuf;
use std::sync::Arc;

use atomo_kernel::{Broker, Principal, RightChecker, Scope};
use atomo_protocol::VfsChangedEvent;
use serde_json::Value;
use url::Url;

use crate::{uri, Vfs};

mod denylist;
mod pattern;

pub use denylist::{Denylist, Protection};
use pattern::{Compiled, Patterns};

pub const FS_READ: &str = "fs.read";
pub const FS_WRITE: &str = "fs.write";
pub const FS_CREATE: &str = "fs.create";

/// Platforms whose default volumes compare names case-insensitively.
const CI: bool = cfg!(any(target_os = "macos", windows));

fn norm(s: &str) -> String {
    if CI {
        s.to_lowercase()
    } else {
        s.to_owned()
    }
}

/// What an operation does to a location; each kind is one `fs.*` right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// stat, list, read, watch.
    Read,
    /// Create a new entry (never replacing one).
    Create,
    /// Replace, rename away, delete, trash.
    Write,
}

impl Access {
    pub fn right(self) -> &'static str {
        match self {
            Access::Read => FS_READ,
            Access::Create => FS_CREATE,
            Access::Write => FS_WRITE,
        }
    }

    /// The access a right name stands for; `None` for rights not defined here.
    pub fn from_right(right: &str) -> Option<Access> {
        match right {
            FS_READ => Some(Access::Read),
            FS_CREATE => Some(Access::Create),
            FS_WRITE => Some(Access::Write),
            _ => None,
        }
    }
}

/// The local path of a `file://` URI, or of the file holding a container
/// (`zip:file:///a.zip!/x` → `/a.zip`).
pub fn local_path(url: &Url) -> Option<PathBuf> {
    let mut url = url.clone();
    while let Some(outer) = uri::split_container(&url).and_then(|c| Url::parse(c.outer).ok()) {
        url = outer;
    }
    (url.scheme() == "file")
        .then(|| url.to_file_path().ok())
        .flatten()
}

/// The rights `atomo.vfs` defines (registered with `define_rights`).
pub struct FsRights {
    vfs: Arc<Vfs>,
    deny: Denylist,
    patterns: Patterns,
}

impl FsRights {
    pub fn new(vfs: Arc<Vfs>, deny: Denylist) -> Self {
        FsRights {
            vfs,
            deny,
            patterns: Patterns::new(dirs::home_dir()),
        }
    }

    fn key(&self, s: &str) -> Option<String> {
        self.vfs.key(s).ok()
    }

    fn under(&self, root: &str, res: &str) -> bool {
        self.key(root)
            .is_some_and(|root| self.under_key(&root, res))
    }

    fn under_key(&self, root: &str, res: &str) -> bool {
        let Some(k) = self.key(res) else {
            return false;
        };
        if k == root
            || (k.starts_with(root)
                && (root.ends_with('/') || k.as_bytes().get(root.len()) == Some(&b'/')))
        {
            return true;
        }
        // The inside of a container is under whatever holds the container.
        Url::parse(res)
            .ok()
            .and_then(|u| uri::split_container(&u).map(|c| c.outer.to_owned()))
            .is_some_and(|outer| self.under_key(root, &outer))
    }

    /// Does `scope` cover `root` and everything under it (a tree, not a
    /// glob that skips some names)?
    pub fn covers_subtree(&self, scope: &Scope, root: &str) -> bool {
        match scope {
            Scope::Any => true,
            Scope::Tree(x) => self.under(x, root),
            Scope::Pattern(p) => match &*self.patterns.compile(p) {
                Compiled::Tree(u) => self.under(u.as_str(), root),
                _ => false,
            },
            Scope::Exact(_) => false,
        }
    }

    /// The directory (canonical URI) a scope lets a provider resolve
    /// beneath: the tree's root, a glob's literal base.
    pub fn scope_root(&self, scope: &Scope) -> Option<Url> {
        match scope {
            Scope::Exact(u) | Scope::Tree(u) => uri::canonicalize(u).ok(),
            Scope::Pattern(p) => match &*self.patterns.compile(p) {
                Compiled::Tree(u) => Some(u.clone()),
                Compiled::Glob { base, .. } => uri::canonicalize(base).ok(),
                Compiled::Invalid => None,
            },
            Scope::Any => uri::canonicalize("file:///").ok(),
        }
    }
}

impl RightChecker for FsRights {
    fn rights(&self) -> Vec<&'static str> {
        vec![FS_READ, FS_WRITE, FS_CREATE]
    }

    fn canonicalize(&self, _right: &str, resource: &str) -> Result<String, String> {
        uri::canonicalize(resource)
            .map(String::from)
            .map_err(|e| e.to_string())
    }

    fn covers(&self, _right: &str, scope: &Scope, res: &str) -> bool {
        match scope {
            Scope::Any => true,
            Scope::Exact(x) => self.key(x).is_some_and(|k| Some(k) == self.key(res)),
            Scope::Tree(x) => self.under(x, res),
            Scope::Pattern(p) => match &*self.patterns.compile(p) {
                Compiled::Tree(u) => self.under(u.as_str(), res),
                Compiled::Glob {
                    matcher,
                    base,
                    dots,
                } => Compiled::glob_matches(matcher, base, *dots, res),
                Compiled::Invalid => false,
            },
        }
    }

    fn implies(&self, held: &str, wanted: &str) -> bool {
        held == wanted || (held == FS_WRITE && wanted == FS_CREATE)
    }

    fn sensitive(&self, right: &str, res: &str) -> Option<String> {
        let access = Access::from_right(right)?;
        let url = Url::parse(res).ok()?;
        let protection = match local_path(&url) {
            Some(path) => self.deny.check(access, &path),
            // Elsewhere (sftp://, archives…) the name rules still apply.
            None => self.deny.check_names(access, &url),
        };
        protection.map(|p| p.to_string())
    }

    fn destructive(&self, right: &str) -> bool {
        right == FS_WRITE
    }

    fn remember_scope(&self, _right: &str, res: &str) -> Scope {
        Scope::Tree(res.to_owned())
    }

    fn intent(&self, access: &str, res: &str) -> Vec<(&'static str, Scope)> {
        let Ok(url) = uri::canonicalize(res) else {
            return Vec::new();
        };
        let tree = || Scope::Tree(url.to_string());
        match access {
            "selection:read" | "picked:read" | "dropped:read" | "opened:read" | "location:read" => {
                vec![(FS_READ, tree())]
            }
            "selection:write" | "picked:write" | "opened:write" | "location:write" => {
                vec![(FS_READ, tree()), (FS_WRITE, tree())]
            }
            "selection:create-siblings" => {
                let mut out = vec![(FS_READ, tree())];
                if let Some(parent) = uri::parent(&url) {
                    out.push((FS_CREATE, Scope::Tree(parent.to_string())));
                }
                out
            }
            _ => Vec::new(),
        }
    }

    fn filter_event(
        &self,
        broker: &Broker,
        principal: &Principal,
        event: &atomo_kernel::Event,
    ) -> Option<Option<Value>> {
        if event.topic != "vfs.changed" {
            return None;
        }
        let Ok(mut changed) = serde_json::from_value::<VfsChangedEvent>(event.payload.clone())
        else {
            return Some(None);
        };
        changed
            .changes
            .retain(|c| broker.allows(principal, FS_READ, &c.uri));
        Some(
            (!changed.changes.is_empty() || changed.overflow)
                .then(|| serde_json::to_value(changed).unwrap_or_default()),
        )
    }

    fn display(&self, _right: &str, res: &str) -> String {
        match Url::parse(res).ok().and_then(|u| local_path(&u)) {
            Some(p) => atomo_kernel::broker::summary::display_path(&p.to_string_lossy()),
            None => res.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests;
