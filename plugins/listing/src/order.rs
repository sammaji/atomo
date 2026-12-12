//! Filtering and ordering of a view's entry ids.

use std::cmp::Ordering;
use std::sync::Arc;

use atomo_protocol::{EntryKind, ListingSpec, SortDirection, SortKey};
use atomo_vfs::Entry;

use crate::chunk::{locate, Chunk};
use crate::collation::{Collation, Strategy};

pub(crate) struct SortContext<'a> {
    pub(crate) chunks: &'a [Arc<Chunk>],
    pub(crate) spec: &'a ListingSpec,
    pub(crate) collation: &'a Collation,
}

impl SortContext<'_> {
    fn chunk(&self, id: u32) -> (&Chunk, usize) {
        let (chunk, offset) = locate(id);
        (&self.chunks[chunk], offset)
    }

    fn entry(&self, id: u32) -> &Entry {
        let (c, o) = self.chunk(id);
        &c.entries[o]
    }

    pub(crate) fn visible(&self, id: u32) -> bool {
        let e = self.entry(id);
        (self.spec.show_hidden || !e.hidden)
            && (self.spec.filter.is_empty() || contains_ci(&e.name, &self.spec.filter))
    }

    fn compare_names(&self, a: u32, b: u32) -> Ordering {
        match self.collation.strategy {
            Strategy::Keys => {
                let ((ca, oa), (cb, ob)) = (self.chunk(a), self.chunk(b));
                ca.key(oa).cmp(cb.key(ob))
            }
            Strategy::Compare => self
                .collation
                .compare(&self.entry(a).name, &self.entry(b).name),
        }
    }

    /// Directories first (if enabled, regardless of direction), then the sort key,
    /// then name, then id so the order is total and deterministic.
    pub(crate) fn compare(&self, a: u32, b: u32) -> Ordering {
        let (ea, eb) = (self.entry(a), self.entry(b));
        if self.spec.directories_first {
            let (da, db) = (
                ea.kind == EntryKind::Directory,
                eb.kind == EntryKind::Directory,
            );
            if da != db {
                return db.cmp(&da);
            }
        }
        let primary = match self.spec.sort {
            SortKey::Name => Ordering::Equal,
            SortKey::Size => ea.size.cmp(&eb.size),
            SortKey::Modified => ea.modified_ms.cmp(&eb.modified_ms),
            SortKey::Kind => compare_kind(ea, eb),
        };
        let ord = primary
            .then_with(|| self.compare_names(a, b))
            .then(a.cmp(&b));
        match self.spec.direction {
            SortDirection::Asc => ord,
            SortDirection::Desc => ord.reverse(),
        }
    }
}

/// "Kind": directories first, then by extension (ASCII case-insensitive).
fn compare_kind(a: &Entry, b: &Entry) -> Ordering {
    fn ext(e: &Entry) -> &str {
        match e.kind {
            EntryKind::Directory => "",
            _ => e
                .name
                .rsplit_once('.')
                .map_or("", |(stem, ext)| if stem.is_empty() { "" } else { ext }),
        }
    }
    let is_file = |e: &Entry| e.kind != EntryKind::Directory;
    is_file(a).cmp(&is_file(b)).then_with(|| {
        Iterator::cmp(
            ext(a).bytes().map(|b| b.to_ascii_lowercase()),
            ext(b).bytes().map(|b| b.to_ascii_lowercase()),
        )
    })
}

/// Merge two sorted id lists; on ties, `a` comes first.
pub(crate) fn merge(a: &[u32], b: &[u32], cmp: impl Fn(u32, u32) -> Ordering) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if cmp(a[i], b[j]) == Ordering::Greater {
            out.push(b[j]);
            j += 1;
        } else {
            out.push(a[i]);
            i += 1;
        }
    }
    out.extend_from_slice(&a[i..]);
    out.extend_from_slice(&b[j..]);
    out
}

fn lowercase_chars(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().flat_map(char::to_lowercase)
}

pub(crate) fn starts_with_ci(name: &str, prefix: &str) -> bool {
    let mut n = lowercase_chars(name);
    lowercase_chars(prefix).all(|p| n.next() == Some(p))
}

pub(crate) fn contains_ci(name: &str, needle: &str) -> bool {
    if name.is_ascii() && needle.is_ascii() {
        let (h, n) = (name.as_bytes(), needle.as_bytes());
        return n.len() <= h.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
    }
    name.to_lowercase().contains(&needle.to_lowercase())
}
