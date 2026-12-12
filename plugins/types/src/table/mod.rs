//! The merged file-type table and name-based detection.
//!
//! Definitions are contributions to `atomo.types/definitions`; this plugin's own
//! manifest carries the built-in table. They are merged in activation order and
//! **later wins**: a definition whose `id` repeats an earlier one replaces it,
//! and a later claim on an extension, filename or glob overrides an earlier
//! claim. Built-ins come first because every contributor activates after the
//! plugin that owns the extension point, so any plugin can override them.
//!
//! Lookup order for a name: exact filename, then definition globs, then the
//! longest known extension (`tar.gz` before `gz`), then `mime_guess`, then
//! `application/octet-stream`. Lookups are case-insensitive (ASCII) and the
//! table hit path does not allocate: [`TypeInfo`] is a bundle of `Arc<str>`s.

mod definition;

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

pub use definition::{TypeDefinition, TypeInfo, TypeKind};

/// Where a name-based answer came from; drives whether sniffing is worthwhile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Table,
    Guess,
    Unknown,
}

/// Extensions shared by unrelated formats: sniff when content is available.
const AMBIGUOUS_EXTENSIONS: &[&str] =
    &["ts", "dat", "bin", "tmp", "data", "out", "img", "db", "obj"];

struct Def {
    info: TypeInfo,
    parent: Option<Arc<str>>,
}

/// An immutable, merged definition table. Rebuilt (not mutated) on registry changes.
pub struct TypeTable {
    definitions: Vec<TypeDefinition>,
    defs: Vec<Def>,
    by_ext: HashMap<Arc<str>, u32>,
    by_name: HashMap<Box<str>, u32>,
    globs: Option<(GlobSet, Vec<u32>)>,
    by_mime: HashMap<Box<str>, u32>,
    folder: TypeInfo,
    unknown: TypeInfo,
}

fn group_of(mime: &str) -> Arc<str> {
    Arc::from(mime.split('/').next().unwrap_or(mime))
}

/// Run `f` on an ASCII-lowercased copy of `s`, on the stack when it is short.
fn with_lower<R>(s: &str, f: impl FnOnce(&str) -> R) -> R {
    let mut buf = [0u8; 64];
    if s.len() <= buf.len() {
        let b = &mut buf[..s.len()];
        b.copy_from_slice(s.as_bytes());
        b.make_ascii_lowercase();
        // ASCII lowercasing keeps UTF-8 valid.
        f(std::str::from_utf8(b).expect("ascii lowercase keeps utf-8"))
    } else {
        f(&s.to_ascii_lowercase())
    }
}

/// Candidate extensions of `name`, longest first: `a.tar.gz` → `tar.gz`, `gz`.
/// A leading dot is not an extension separator (`.bashrc` has none).
fn extensions(name: &str) -> impl Iterator<Item = &str> {
    let last = name.rfind('.').filter(|&i| i > 0 && i + 1 < name.len());
    let second = last.and_then(|l| name[..l].rfind('.').filter(|&i| i > 0));
    second
        .map(|i| &name[i + 1..])
        .into_iter()
        .chain(last.map(|i| &name[i + 1..]))
}

impl TypeTable {
    /// Merge definitions in order (later wins). Invalid globs are skipped.
    pub fn new(definitions: impl IntoIterator<Item = TypeDefinition>) -> TypeTable {
        // Same id: the later definition replaces the earlier one in place.
        let mut merged: Vec<TypeDefinition> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        for def in definitions {
            match index.get(&def.id) {
                Some(&i) => merged[i] = def,
                None => {
                    index.insert(def.id.clone(), merged.len());
                    merged.push(def);
                }
            }
        }

        let mut defs = Vec::with_capacity(merged.len());
        let mut by_ext: HashMap<Arc<str>, u32> = HashMap::new();
        let mut by_name: HashMap<Box<str>, u32> = HashMap::new();
        let mut by_mime: HashMap<Box<str>, u32> = HashMap::new();
        let mut globs = GlobSetBuilder::new();
        let mut glob_owners = Vec::new();
        // Claims are applied in merged order, so a later definition's claims win.
        for (i, d) in merged.iter().enumerate() {
            let i = i as u32;
            let mime: Arc<str> = Arc::from(d.mime.to_ascii_lowercase());
            defs.push(Def {
                info: TypeInfo {
                    group: group_of(&mime),
                    mime: mime.clone(),
                    kind: d.kind,
                    description: Arc::from(d.description.as_str()),
                    extension: None,
                },
                parent: d
                    .parent
                    .as_deref()
                    .map(|p| Arc::from(p.to_ascii_lowercase())),
            });
            for e in &d.extensions {
                let e = e.trim_start_matches('.').to_ascii_lowercase();
                if !e.is_empty() {
                    by_ext.insert(Arc::from(e), i);
                }
            }
            for n in &d.filenames {
                by_name.insert(n.to_ascii_lowercase().into(), i);
            }
            for g in &d.globs {
                if let Ok(glob) = GlobBuilder::new(g)
                    .case_insensitive(true)
                    .literal_separator(true)
                    .build()
                {
                    globs.add(glob);
                    glob_owners.push(i);
                }
            }
            by_mime.insert(mime.as_ref().into(), i);
            for a in &d.aliases {
                by_mime.entry(a.to_ascii_lowercase().into()).or_insert(i);
            }
        }
        // A type's own MIME beats another definition's alias for it.
        for (i, d) in defs.iter().enumerate() {
            by_mime.insert(d.info.mime.as_ref().into(), i as u32);
        }
        let globs = (!glob_owners.is_empty())
            .then(|| globs.build().ok().map(|set| (set, glob_owners)))
            .flatten();

        let folder = by_mime
            .get("inode/directory")
            .map(|&i| defs[i as usize].info.clone())
            .unwrap_or_else(|| TypeInfo {
                mime: Arc::from("inode/directory"),
                kind: TypeKind::Folder,
                group: Arc::from("inode"),
                description: Arc::from("Folder"),
                extension: None,
            });
        let unknown = TypeInfo {
            mime: Arc::from("application/octet-stream"),
            kind: TypeKind::Other,
            group: Arc::from("application"),
            description: Arc::from("File"),
            extension: None,
        };
        TypeTable {
            definitions: merged,
            defs,
            by_ext,
            by_name,
            globs,
            by_mime,
            folder,
            unknown,
        }
    }

    /// The merged definitions, in merge order.
    pub fn definitions(&self) -> &[TypeDefinition] {
        &self.definitions
    }

    /// Detect from the name alone. No allocation when the table knows the name.
    pub fn detect(&self, name: &str, is_dir: bool) -> TypeInfo {
        self.detect_source(name, is_dir).0
    }

    pub(crate) fn detect_source(&self, name: &str, is_dir: bool) -> (TypeInfo, Source) {
        if is_dir {
            return (self.folder.clone(), Source::Table);
        }
        if let Some(i) = with_lower(name, |n| self.by_name.get(n).copied()) {
            let mut info = self.defs[i as usize].info.clone();
            info.extension = extensions(name).last().and_then(|e| self.ext_key(e));
            return (info, Source::Table);
        }
        if let Some((set, owners)) = self.globs.as_ref().filter(|(set, _)| set.is_match(name)) {
            if let Some(&m) = set.matches(name).iter().max() {
                let mut info = self.defs[owners[m] as usize].info.clone();
                info.extension = extensions(name).last().and_then(|e| self.ext_key(e));
                return (info, Source::Table);
            }
        }
        for ext in extensions(name) {
            if let Some((key, &i)) = with_lower(ext, |e| self.by_ext.get_key_value(e)) {
                let mut info = self.defs[i as usize].info.clone();
                info.extension = Some(key.clone());
                return (info, Source::Table);
            }
        }
        if let Some(ext) = extensions(name).last() {
            if let Some(mime) = mime_guess::from_ext(ext).first_raw() {
                let mut info = self.info_for_mime(mime);
                info.extension = Some(Arc::from(ext.to_ascii_lowercase()));
                return (info, Source::Guess);
            }
            let mut info = self.unknown.clone();
            info.extension = Some(Arc::from(ext.to_ascii_lowercase()));
            return (info, Source::Unknown);
        }
        (self.unknown.clone(), Source::Unknown)
    }

    fn ext_key(&self, ext: &str) -> Option<Arc<str>> {
        with_lower(ext, |e| {
            self.by_ext.get_key_value(e).map(|(k, _)| k.clone())
        })
    }

    /// Whether the name-based answer is worth confirming by content.
    pub(crate) fn is_ambiguous(&self, info: &TypeInfo, source: Source) -> bool {
        source != Source::Table
            || info
                .extension
                .as_deref()
                .is_some_and(|e| AMBIGUOUS_EXTENSIONS.contains(&e))
    }

    /// The table's entry for a MIME type (or alias), else a generic one.
    pub fn info_for_mime(&self, mime: &str) -> TypeInfo {
        match with_lower(mime, |m| self.by_mime.get(m).copied()) {
            Some(i) => self.defs[i as usize].info.clone(),
            None => {
                let kind = TypeKind::from_mime(mime);
                TypeInfo {
                    mime: Arc::from(mime.to_ascii_lowercase()),
                    kind,
                    group: group_of(&mime.to_ascii_lowercase()),
                    description: Arc::from(kind.generic_description()),
                    extension: None,
                }
            }
        }
    }

    /// The canonical spelling of a MIME type (resolving aliases), lowercase.
    pub fn canonical_mime<'a>(&'a self, mime: &'a str) -> Cow<'a, str> {
        match with_lower(mime, |m| self.by_mime.get(m).copied()) {
            Some(i) => Cow::Borrowed(&self.defs[i as usize].info.mime),
            None if mime.bytes().any(|b| b.is_ascii_uppercase()) => {
                Cow::Owned(mime.to_ascii_lowercase())
            }
            None => Cow::Borrowed(mime),
        }
    }

    /// The declared or implied supertype: `parent`, else `+xml`/`+json` suffixes, else
    /// `text/plain` for any other `text/*`.
    fn parent_of(&self, mime: &str) -> Option<Arc<str>> {
        if let Some(&i) = self.by_mime.get(mime) {
            if let Some(p) = &self.defs[i as usize].parent {
                return Some(p.clone());
            }
        }
        if mime.ends_with("+xml") && mime != "application/xml" {
            return Some(Arc::from("application/xml"));
        }
        if mime.ends_with("+json") && mime != "application/json" {
            return Some(Arc::from("application/json"));
        }
        if mime.starts_with("text/") && mime != "text/plain" {
            return Some(Arc::from("text/plain"));
        }
        None
    }

    /// `mime` is `of` or a subtype of it. `of` may be a wildcard (`image/*`, `*/*`, `*`).
    /// Aliases are resolved and the `parent` chain is followed.
    pub fn is_subtype(&self, mime: &str, of: &str) -> bool {
        if of == "*" || of == "*/*" {
            return true;
        }
        let of = self.canonical_mime(of);
        let mut cur: Arc<str> = Arc::from(self.canonical_mime(mime).as_ref());
        for _ in 0..16 {
            if mime_matches(&cur, &of) {
                return true;
            }
            match self.parent_of(&cur) {
                Some(p) => cur = Arc::from(self.canonical_mime(&p).as_ref()),
                None => return false,
            }
        }
        false
    }
}

/// Direct match: equal (ASCII case-insensitive), or `of` is `type/*` with the same top level.
pub fn mime_matches(mime: &str, of: &str) -> bool {
    if of == "*" || of == "*/*" {
        return true;
    }
    match of.strip_suffix("/*") {
        Some(top) => mime
            .split_once('/')
            .is_some_and(|(t, _)| t.eq_ignore_ascii_case(top)),
        None => mime.eq_ignore_ascii_case(of),
    }
}

#[cfg(test)]
mod tests;
