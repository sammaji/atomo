//! Manifest path patterns (`~/Documents`, `/srv/data`, `~/Notes/**/*.md`,
//! `file:///…`), compiled once and cached.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use globset::{GlobBuilder, GlobMatcher};
use parking_lot::Mutex;
use percent_encoding::percent_decode_str;
use url::Url;

use super::CI;
use crate::uri;

const GLOB_CHARS: [char; 4] = ['*', '?', '[', '{'];

/// A compiled manifest pattern.
pub(super) enum Compiled {
    /// No glob characters: a tree, as a canonical URI.
    Tree(Url),
    /// A glob over the decoded URI.
    Glob {
        matcher: GlobMatcher,
        /// The literal prefix before the first glob character, up to its
        /// last `/` (a directory URI string).
        base: String,
        /// The pattern itself names a hidden (dot) segment below `base`.
        dots: bool,
    },
    Invalid,
}

impl Compiled {
    /// Does the glob match the (percent-encoded) URI `res`? A glob never
    /// matches a hidden file or folder below its literal base unless the
    /// pattern names a dot segment itself: `$HOME/*` must not reach `~/.ssh`
    /// (the mistake behind Tauri's CVE-2023-34460).
    pub(super) fn glob_matches(matcher: &GlobMatcher, base: &str, dots: bool, res: &str) -> bool {
        let decoded = percent_decode_str(res).decode_utf8_lossy();
        let rest = if CI {
            decoded
                .to_lowercase()
                .strip_prefix(&base.to_lowercase())
                .map(str::to_owned)
        } else {
            decoded.strip_prefix(base).map(str::to_owned)
        };
        match rest {
            Some(rest) => {
                (dots || !rest.split('/').any(|s| s.starts_with('.')))
                    && matcher.is_match(&*decoded)
            }
            None => false,
        }
    }
}

/// Compiles patterns relative to the user's home directory, caching them.
pub(super) struct Patterns {
    home: Option<PathBuf>,
    cache: Mutex<HashMap<String, Arc<Compiled>>>,
}

impl Patterns {
    pub(super) fn new(home: Option<PathBuf>) -> Self {
        Patterns {
            home,
            cache: Default::default(),
        }
    }

    /// `~/x`, `/x`, `C:\x` or a URI → a URI string (glob characters kept).
    fn pattern_uri(&self, p: &str) -> Option<String> {
        let expanded = match p.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
                let home = self.home.as_ref()?.to_string_lossy().replace('\\', "/");
                format!("{}{}", home.trim_end_matches('/'), rest.replace('\\', "/"))
            }
            _ => p.replace('\\', "/"),
        };
        if expanded.starts_with('/') {
            Some(format!("file://{expanded}"))
        } else if expanded.len() > 2 && expanded.as_bytes()[1] == b':' {
            Some(format!("file:///{expanded}"))
        } else if expanded.contains(':') {
            Some(expanded)
        } else {
            None
        }
    }

    pub(super) fn compile(&self, p: &str) -> Arc<Compiled> {
        if let Some(c) = self.cache.lock().get(p) {
            return c.clone();
        }
        let compiled = Arc::new(match self.pattern_uri(p) {
            None => Compiled::Invalid,
            Some(u) if !u.contains(GLOB_CHARS) => match uri::canonicalize(&u) {
                Ok(url) => Compiled::Tree(url),
                Err(_) => Compiled::Invalid,
            },
            Some(u) => compile_glob(&u),
        });
        self.cache.lock().insert(p.to_owned(), compiled.clone());
        compiled
    }
}

fn compile_glob(u: &str) -> Compiled {
    let decoded = percent_decode_str(u).decode_utf8_lossy().into_owned();
    let first = decoded.find(GLOB_CHARS).unwrap_or(decoded.len());
    let base = decoded[..first]
        .rfind('/')
        .map_or(String::new(), |i| decoded[..=i].to_owned());
    let dots = decoded[base.len()..].split('/').any(|s| s.starts_with('.'));
    match GlobBuilder::new(&decoded)
        .literal_separator(true)
        .case_insensitive(CI)
        .build()
    {
        Ok(g) => Compiled::Glob {
            matcher: g.compile_matcher(),
            base,
            dots,
        },
        Err(_) => Compiled::Invalid,
    }
}
