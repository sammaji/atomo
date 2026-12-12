//! User associations: a glob-to-contribution map that overrides ranking.

use std::collections::BTreeMap;

use globset::GlobMatcher;

use super::{glob, ResourceInfo, SelectorError};

/// User associations: glob → contribution ID (e.g. `{"*.md": "acme.md-preview"}`).
///
/// When several globs match, the most specific pattern wins: literal names
/// first, then longer patterns, then lexicographic order (deterministic).
#[derive(Debug, Clone, Default)]
pub struct Associations {
    /// Sorted by precedence.
    entries: Vec<(GlobMatcher, bool, String)>,
    errors: Vec<SelectorError>,
}

impl Associations {
    pub fn new<K: AsRef<str>, V: AsRef<str>>(map: impl IntoIterator<Item = (K, V)>) -> Self {
        let mut pairs: Vec<(String, String)> = map
            .into_iter()
            .map(|(k, v)| (k.as_ref().to_owned(), v.as_ref().to_owned()))
            .collect();
        let literal = |p: &str| !p.contains(['*', '?', '[', '{']);
        pairs.sort_by(|(a, _), (b, _)| {
            literal(b)
                .cmp(&literal(a))
                .then(b.len().cmp(&a.len()))
                .then(a.cmp(b))
        });
        let mut out = Associations::default();
        for (pattern, id) in pairs {
            match glob(&pattern) {
                Ok(g) => out
                    .entries
                    .push((g.compile_matcher(), pattern.contains('/'), id)),
                Err(e) => out.errors.push(e),
            }
        }
        out
    }

    /// From a setting value: a JSON object of glob → ID. Non-string values are ignored.
    pub fn from_value(value: Option<&serde_json::Value>) -> Self {
        let map: BTreeMap<String, String> = value
            .and_then(|v| v.as_object())
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        Self::new(map)
    }

    /// Patterns that failed to compile (they are ignored).
    pub fn errors(&self) -> &[SelectorError] {
        &self.errors
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The associated contribution ID for one item.
    pub fn lookup(&self, item: &ResourceInfo) -> Option<&str> {
        self.entries
            .iter()
            .find(|(g, by_path, _)| {
                g.is_match(if *by_path {
                    item.path.unwrap_or(item.name)
                } else {
                    item.name
                })
            })
            .map(|(_, _, id)| id.as_str())
    }

    /// The associated ID for a selection: only when every item agrees.
    pub fn lookup_all(&self, items: &[ResourceInfo]) -> Option<&str> {
        let (first, rest) = items.split_first()?;
        let id = self.lookup(first)?;
        rest.iter()
            .all(|i| self.lookup(i) == Some(id))
            .then_some(id)
    }
}
