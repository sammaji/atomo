//! Selectors: the matching language every file-related contribution uses, and
//! ranking for `ranked` extension points.
//!
//! A [`Selector`] has two sorts of criteria:
//!
//! - **Constraints** (`schemes`, `kinds`, `providerCaps`, `maxSize`): every one
//!   given must hold.
//! - **Type criteria** (`filenames`, `extensions`, `mimeTypes`, `magic`, `globs`):
//!   alternatives; any one suffices. With none, the selector is a catch-all.
//!
//! [`Selector::specificity`] reports the most specific type criterion that
//! matched; [`rank`] orders candidates by user association, then specificity,
//! then `priority`, then tier, then contribution order.
//!
//! Matching details: filenames and extensions compare ASCII case-insensitively,
//! as do globs. A glob containing `/` matches the resource path, any other glob
//! the file name. `mimeTypes` honor wildcards (`image/*`) and, when the
//! resource carries the [`Types`](crate::Types) service, aliases and the
//! `parent` chain (`text/plain` matches `text/x-rust`); a parent-chain match
//! ranks as a MIME wildcard, an exact (or alias) match as a full MIME type.
//! `*/*` is a catch-all. A `magic` pattern needs the resource's prefix bytes
//! and never matches without them. An unknown size passes `maxSize`.

mod associations;
mod rank;
mod resource;

use std::sync::OnceLock;

use atomo_protocol::EntryKind;
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::TypeInfo;

pub use associations::Associations;
pub use rank::{rank, rank_selection, tier_rank, Candidate, Rankable, Ranked};
pub use resource::ResourceInfo;

/// How a selector applies to a multi-selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "SelectorMatch")]
pub enum MatchMode {
    /// Every selected item must match.
    #[default]
    All,
    /// At least one selected item must match.
    Any,
}

/// `{offset, hex}`: bytes expected at `offset` in the content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct MagicPattern {
    #[serde(default)]
    pub offset: usize,
    /// Hex digits, e.g. `"FF0A"` (spaces allowed).
    pub hex: String,
}

/// A selector, exactly as contributions write it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct Selector {
    #[serde(rename = "match", default)]
    #[ts(optional, as = "Option<MatchMode>")]
    pub match_mode: MatchMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub schemes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<EntryKind>>")]
    pub kinds: Vec<EntryKind>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub mime_types: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub extensions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub filenames: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub globs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<MagicPattern>>")]
    pub magic: Vec<MagicPattern>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub provider_caps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub max_size: Option<u64>,
    #[serde(skip)]
    #[ts(skip)]
    compiled: OnceLock<Compiled>,
}

impl PartialEq for Selector {
    fn eq(&self, o: &Self) -> bool {
        self.match_mode == o.match_mode
            && self.schemes == o.schemes
            && self.kinds == o.kinds
            && self.mime_types == o.mime_types
            && self.extensions == o.extensions
            && self.filenames == o.filenames
            && self.globs == o.globs
            && self.magic == o.magic
            && self.provider_caps == o.provider_caps
            && self.max_size == o.max_size
    }
}

#[derive(Debug, Clone, Default)]
struct Compiled {
    /// Globs over the name, and globs over the path (those containing `/`).
    name_globs: Option<GlobSet>,
    path_globs: Option<GlobSet>,
    magic: Vec<(usize, Vec<u8>)>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SelectorError {
    #[error("invalid glob `{0}`: {1}")]
    Glob(String, String),
    #[error("invalid magic hex `{0}`")]
    Hex(String),
    #[error("invalid selector: {0}")]
    Parse(String),
}

/// How specifically a selector matched, least to most specific. Ordered, so `a > b` means `a` is more specific.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Specificity {
    CatchAll,
    Glob,
    MimeWildcard,
    Magic,
    FullMime,
    Extension,
    Filename,
}

/// A contribution's declared `priority` (VS Code custom-editor style).
/// Ordered best first: `Default < Option < Fallback`.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "SelectorPriority")]
pub enum Priority {
    #[default]
    Default,
    Option,
    Fallback,
}

fn parse_hex(s: &str) -> Option<Vec<u8>> {
    let digits: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if digits.is_empty() || !digits.len().is_multiple_of(2) {
        return None;
    }
    digits
        .chunks(2)
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
        .collect()
}

pub(super) fn glob(pattern: &str) -> Result<globset::Glob, SelectorError> {
    GlobBuilder::new(pattern)
        .case_insensitive(true)
        .literal_separator(true)
        .build()
        .map_err(|e| SelectorError::Glob(pattern.to_owned(), e.kind().to_string()))
}

fn ends_with_ext(name: &str, ext: &str) -> bool {
    let ext = ext.trim_start_matches('.');
    // `name` must have a non-empty stem before `.ext` (`.rs` alone is not a Rust file).
    name.len() > ext.len() + 1
        && name.is_char_boundary(name.len() - ext.len() - 1)
        && name.as_bytes()[name.len() - ext.len() - 1] == b'.'
        && name[name.len() - ext.len()..].eq_ignore_ascii_case(ext)
        && !ext.is_empty()
}

impl Selector {
    /// Parse a selector from JSON (e.g. a contribution's `selector` field).
    pub fn from_value(value: &serde_json::Value) -> Result<Selector, SelectorError> {
        let s: Selector = serde_json::from_value(value.clone())
            .map_err(|e| SelectorError::Parse(e.to_string()))?;
        s.validate()?;
        Ok(s)
    }

    /// Check globs and magic patterns. Invalid ones never match.
    pub fn validate(&self) -> Result<(), SelectorError> {
        for g in &self.globs {
            glob(g)?;
        }
        for m in &self.magic {
            parse_hex(&m.hex).ok_or_else(|| SelectorError::Hex(m.hex.clone()))?;
        }
        Ok(())
    }

    fn compiled(&self) -> &Compiled {
        self.compiled.get_or_init(|| {
            let mut name = GlobSetBuilder::new();
            let mut path = GlobSetBuilder::new();
            let (mut n, mut p) = (0, 0);
            for g in &self.globs {
                if let Ok(compiled) = glob(g) {
                    if g.contains('/') {
                        path.add(compiled);
                        p += 1;
                    } else {
                        name.add(compiled);
                        n += 1;
                    }
                }
            }
            Compiled {
                name_globs: (n > 0).then(|| name.build().ok()).flatten(),
                path_globs: (p > 0).then(|| path.build().ok()).flatten(),
                magic: self
                    .magic
                    .iter()
                    .filter_map(|m| Some((m.offset, parse_hex(&m.hex)?)))
                    .collect(),
            }
        })
    }

    /// No type criteria: matches anything that passes the constraints.
    pub fn is_catch_all(&self) -> bool {
        self.filenames.is_empty()
            && self.extensions.is_empty()
            && self.globs.is_empty()
            && self.magic.is_empty()
            && self.mime_types.iter().all(|m| m == "*/*" || m == "*")
    }

    /// Whether matching can use content bytes (callers read a prefix only then).
    pub fn needs_prefix(&self) -> bool {
        !self.magic.is_empty()
    }

    pub fn matches(&self, item: &ResourceInfo) -> bool {
        self.specificity(item).is_some()
    }

    /// How specifically this selector matches `item`, or `None` if it doesn't.
    pub fn specificity(&self, item: &ResourceInfo) -> Option<Specificity> {
        if !self.schemes.is_empty()
            && !self
                .schemes
                .iter()
                .any(|s| s.eq_ignore_ascii_case(item.scheme))
        {
            return None;
        }
        if !self.kinds.is_empty() && !self.kinds.contains(&item.kind) {
            return None;
        }
        if !self
            .provider_caps
            .iter()
            .all(|c| item.provider_caps.contains(c))
        {
            return None;
        }
        if let (Some(max), Some(size)) = (self.max_size, item.size) {
            if size > max {
                return None;
            }
        }
        if self.is_catch_all() {
            return Some(Specificity::CatchAll);
        }

        if self
            .filenames
            .iter()
            .any(|f| f.eq_ignore_ascii_case(item.name))
        {
            return Some(Specificity::Filename);
        }
        if self.extensions.iter().any(|e| ends_with_ext(item.name, e)) {
            return Some(Specificity::Extension);
        }
        let mut best = None;
        if !self.mime_types.is_empty() {
            let detected: Option<TypeInfo>;
            let mime = match (item.mime, item.types) {
                (Some(m), _) => Some(m),
                (None, Some(types)) => {
                    detected = Some(types.detect(item.name, item.kind == EntryKind::Directory));
                    detected.as_ref().map(|d| &*d.mime)
                }
                (None, None) => None,
            };
            if let Some(mime) = mime {
                let canonical = item.types.map(|t| t.canonical_mime(mime));
                let canonical = canonical.as_deref().unwrap_or(mime);
                let mut wildcard = false;
                for of in &self.mime_types {
                    if of == "*/*" || of == "*" {
                        continue;
                    }
                    if of.ends_with("/*") {
                        wildcard |= crate::mime_matches(canonical, of)
                            || item.types.is_some_and(|t| t.is_subtype(canonical, of));
                        continue;
                    }
                    let of_canonical = item.types.map(|t| t.canonical_mime(of));
                    if canonical.eq_ignore_ascii_case(of_canonical.as_deref().unwrap_or(of)) {
                        return Some(Specificity::FullMime);
                    }
                    wildcard |= item.types.is_some_and(|t| t.is_subtype(canonical, of));
                }
                if wildcard {
                    best = Some(Specificity::MimeWildcard);
                }
            }
        }
        if let Some(prefix) = item.prefix {
            let c = self.compiled();
            if c.magic
                .iter()
                .any(|(off, bytes)| prefix.get(*off..*off + bytes.len()) == Some(bytes))
            {
                return Some(Specificity::Magic);
            }
        }
        if best.is_some() {
            return best;
        }
        if !self.globs.is_empty() {
            let c = self.compiled();
            let by_name = c.name_globs.as_ref().is_some_and(|g| g.is_match(item.name));
            let by_path = c
                .path_globs
                .as_ref()
                .is_some_and(|g| g.is_match(item.path.unwrap_or(item.name)));
            if by_name || by_path {
                return Some(Specificity::Glob);
            }
        }
        None
    }

    /// Whether the selector applies to a selection, honoring `match` (`all`/`any`).
    /// An empty selection never matches.
    pub fn matches_all(&self, items: &[ResourceInfo]) -> bool {
        self.selection_specificity(items).is_some()
    }

    /// Specificity over a selection: for `all`, the weakest item's; for `any`, the strongest.
    pub fn selection_specificity(&self, items: &[ResourceInfo]) -> Option<Specificity> {
        if items.is_empty() {
            return None;
        }
        let mut each = items.iter().map(|i| self.specificity(i));
        match self.match_mode {
            MatchMode::All => each.try_fold(Specificity::Filename, |acc, s| s.map(|s| acc.min(s))),
            MatchMode::Any => each.flatten().max(),
        }
    }
}

#[cfg(test)]
mod tests;
