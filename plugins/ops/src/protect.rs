//! The built-in "protected folders" hook (`ops.protectedFolders`): a policy
//! such as "never delete anything inside ~/Documents/Taxes", shipped as a
//! real feature and as the reference [`OpHook`].
//!
//! Each setting entry is a path or glob (`~/Documents/Taxes`,
//! `/Volumes/Archive/**/*.raw`) matched against `file:` paths, or a URI
//! (`mem:///protected`) matched against that scheme's URIs. A protected entry
//! covers everything below it. Trashing, deleting, moving or renaming a
//! protected item, an item inside one, or a folder that contains one is
//! vetoed, as is overwriting one with `replace`.

use atomo_vfs::uri;
use globset::{GlobBuilder, GlobMatcher};

use crate::hooks::{
    match_path, FailMode, HookDecision, HookFuture, HookOrder, HookSpec, ItemRole, OpHook,
    PlanSummary,
};
use crate::model::OpKind;
use crate::settings::{Settings, PROTECTED_SETTING};

pub const PROTECTED_HOOK_ID: &str = "atomo.ops.protectedFolders";

pub fn protected_spec() -> HookSpec {
    HookSpec {
        deadline_ms: 1000,
        on_timeout: FailMode::FailClosed,
        order: HookOrder::Pre,
        ..HookSpec::new(PROTECTED_HOOK_ID, "atomo.ops")
    }
}

pub(crate) struct ProtectedFolders {
    pub settings: Settings,
}

struct Pattern {
    /// As the user wrote it (for the veto message).
    display: String,
    /// `None` for file paths, `Some(scheme)` for URI patterns.
    scheme: Option<String>,
    matcher: GlobMatcher,
    /// The literal prefix before any glob character (a folder that contains
    /// protected items, so trashing its ancestors is refused too).
    literal: String,
}

fn compile(entry: &str) -> Option<Pattern> {
    let entry = entry.trim();
    if entry.is_empty() {
        return None;
    }
    let (scheme, path) = if let Some(rest) = entry.strip_prefix('~') {
        let home = dirs::home_dir()?;
        (
            None,
            format!("{}{rest}", home.to_string_lossy().replace('\\', "/")),
        )
    } else if entry.contains("://") || entry.starts_with("file:") {
        let url = uri::canonicalize(entry).ok()?;
        if url.scheme() == "file" {
            (None, match_path(&url))
        } else {
            (Some(url.scheme().to_owned()), match_path(&url))
        }
    } else {
        (None, entry.replace('\\', "/"))
    };
    let path = path.trim_end_matches('/').to_owned();
    let path = if path.is_empty() {
        "/".to_owned()
    } else {
        path
    };
    let literal_end = path.find(['*', '?', '[', '{']).unwrap_or(path.len());
    let literal =
        path[..literal_end]
            .rsplit_once('/')
            .map_or(path[..literal_end].to_owned(), |(dir, _)| {
                if literal_end == path.len() {
                    path.clone()
                } else {
                    dir.to_owned()
                }
            });
    let matcher = GlobBuilder::new(&path)
        .literal_separator(true)
        .case_insensitive(cfg!(any(target_os = "macos", windows)) && scheme.is_none())
        .build()
        .ok()?
        .compile_matcher();
    Some(Pattern {
        display: entry.to_owned(),
        scheme,
        matcher,
        literal,
    })
}

impl Pattern {
    /// `path` is protected: it or one of its ancestors matches.
    fn covers(&self, path: &str) -> bool {
        let mut at = path;
        loop {
            if self.matcher.is_match(at) {
                return true;
            }
            match at.rsplit_once('/') {
                Some(("", _)) if at != "/" => at = "/",
                Some((parent, _)) if !parent.is_empty() => at = parent,
                _ => return false,
            }
        }
    }

    /// `path` is a folder that contains protected items.
    fn inside(&self, path: &str) -> bool {
        let path = path.trim_end_matches('/');
        self.literal.starts_with(path)
            && (self.literal.len() == path.len()
                || path.is_empty()
                || self.literal.as_bytes()[path.len()] == b'/')
    }
}

impl ProtectedFolders {
    fn patterns(&self) -> Vec<Pattern> {
        self.settings
            .protected_folders()
            .iter()
            .filter_map(|entry| compile(entry))
            .collect()
    }

    fn check(&self, summary: &PlanSummary) -> HookDecision {
        let patterns = self.patterns();
        if patterns.is_empty() {
            return HookDecision::Allow;
        }
        for item in &summary.matched {
            let consumes = item.role == ItemRole::Source
                && matches!(
                    item.kind,
                    OpKind::Trash | OpKind::DeletePermanently | OpKind::Move | OpKind::Rename
                );
            if !consumes && item.role != ItemRole::Overwrite {
                continue;
            }
            let Ok(url) = uri::canonicalize(&item.uri) else {
                continue;
            };
            let path = match_path(&url);
            for p in &patterns {
                let scheme_ok = match &p.scheme {
                    None => url.scheme() == "file",
                    Some(s) => s == url.scheme(),
                };
                if !scheme_ok {
                    continue;
                }
                let verb = match (item.role, item.kind) {
                    (ItemRole::Overwrite, _) => "replace",
                    (_, OpKind::Trash) => "trash",
                    (_, OpKind::DeletePermanently) => "delete",
                    (_, OpKind::Rename) => "rename",
                    _ => "move",
                };
                if p.covers(&path) {
                    return HookDecision::Veto {
                        reason: format!(
                            "cannot {verb} {}: it is in the protected folder {} ({PROTECTED_SETTING})",
                            item.uri, p.display
                        ),
                    };
                }
                if item.role == ItemRole::Source && p.inside(&path) {
                    return HookDecision::Veto {
                        reason: format!(
                            "cannot {verb} {}: it contains the protected folder {} ({PROTECTED_SETTING})",
                            item.uri, p.display
                        ),
                    };
                }
            }
        }
        HookDecision::Allow
    }
}

impl OpHook for ProtectedFolders {
    fn will_apply<'a>(&'a self, summary: &'a PlanSummary) -> HookFuture<'a, HookDecision> {
        let decision = self.check(summary);
        Box::pin(async move { decision })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_cover_descendants_and_know_their_ancestors() {
        let p = compile("mem:///protected").unwrap();
        assert_eq!(p.scheme.as_deref(), Some("mem"));
        assert!(p.covers("/protected"));
        assert!(p.covers("/protected/a/b.txt"));
        assert!(!p.covers("/protectedness"));
        assert!(p.inside("/"));
        assert!(!p.inside("/other"));

        let g = compile("/data/**/*.raw").unwrap();
        assert!(g.covers("/data/x/y.raw"));
        assert!(g.covers("/data/y.raw/inner"));
        assert!(!g.covers("/data/x/y.jpg"));
        assert!(g.inside("/"));
        assert!(g.inside("/data"));
        // Known limitation: a folder below a wildcard is not known to hold matches.
        assert!(!g.inside("/data/x"));
        assert_eq!(g.literal, "/data");
    }
}
