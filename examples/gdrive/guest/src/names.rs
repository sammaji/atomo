//! Display names: Drive names are free text and need not be unique within a
//! folder, while a path segment must be a valid, unique file name.
//!
//! - [`sanitize`] makes a name valid: separators become look-alike
//!   characters, control characters are dropped, and empty or dot names get
//!   a placeholder.
//! - [`disambiguate`] makes names unique within one folder. Of the items
//!   sharing a name, the oldest (by creation time, then ID) keeps it; the
//!   others get ` ~<ID prefix>` before their extension (`notes ~1a2b3c.txt`).
//!   The suffix comes from the item's own ID, so an item keeps its path when
//!   other duplicates are added, and loses the suffix only when the older
//!   ones are gone.

use std::collections::{BTreeMap, HashSet};

/// Shortest ID prefix used in a suffix.
const SHORT_ID: usize = 6;

/// A name every platform accepts as one path segment.
pub fn sanitize(name: &str) -> String {
    let out: String = name
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '/' => '\u{2215}',  // ∕ DIVISION SLASH
            '\\' => '\u{29F5}', // ⧵ REVERSE SOLIDUS OPERATOR
            c => c,
        })
        .collect();
    if out.trim().is_empty() || out == "." || out == ".." {
        return "(untitled)".to_owned();
    }
    out
}

/// One item competing for a name in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate<'a> {
    /// Sanitized.
    pub name: &'a str,
    pub id: &'a str,
    /// Sorts oldest first (an RFC 3339 UTC timestamp compares as text).
    pub created: &'a str,
    /// Folders get the suffix at the end, files before the extension.
    pub is_folder: bool,
}

/// Unique display names for `items`, in their order.
pub fn disambiguate(items: &[Candidate<'_>]) -> Vec<String> {
    let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, item) in items.iter().enumerate() {
        groups.entry(item.name).or_default().push(i);
    }
    let mut taken: HashSet<String> = groups.keys().map(|n| (*n).to_owned()).collect();
    let mut out: Vec<String> = items.iter().map(|c| c.name.to_owned()).collect();
    for indices in groups.values().filter(|g| g.len() > 1) {
        let mut ordered = indices.clone();
        ordered.sort_by_key(|&i| (items[i].created, items[i].id));
        for &i in &ordered[1..] {
            let name = suffixed(&items[i], &taken);
            taken.insert(name.clone());
            out[i] = name;
        }
    }
    out
}

/// `stem ~<prefix>.ext`, with the shortest ID prefix (at least
/// [`SHORT_ID`] characters) that no other name in the folder uses.
fn suffixed(item: &Candidate<'_>, taken: &HashSet<String>) -> String {
    let (stem, ext) = split_extension(item.name, item.is_folder);
    let mut len = SHORT_ID.min(item.id.len());
    loop {
        let prefix: String = item.id.chars().take(len).collect();
        let name = format!("{stem} ~{prefix}{ext}");
        if !taken.contains(&name) || len >= item.id.chars().count() {
            return name;
        }
        len += 1;
    }
}

/// `("report", ".pdf")`; dotfiles and folders have no extension.
fn split_extension(name: &str, is_folder: bool) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if !is_folder && i > 0 && i + 1 < name.len() => name.split_at(i),
        _ => (name, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file<'a>(name: &'a str, id: &'a str, created: &'a str) -> Candidate<'a> {
        Candidate {
            name,
            id,
            created,
            is_folder: false,
        }
    }

    #[test]
    fn sanitizes_invalid_names() {
        assert_eq!(sanitize("a/b\\c"), "a\u{2215}b\u{29F5}c");
        assert_eq!(sanitize("tab\there\n"), "tabhere");
        assert_eq!(sanitize("Meeting 10:30"), "Meeting 10:30");
        for bad in ["", ".", "..", "   ", "\n"] {
            assert_eq!(sanitize(bad), "(untitled)", "{bad:?}");
        }
    }

    #[test]
    fn oldest_duplicate_keeps_the_name() {
        let items = [
            file("notes.txt", "BBBBBBBBBB", "2024-02-01T00:00:00Z"),
            file("other.txt", "CCCCCCCCCC", "2024-01-01T00:00:00Z"),
            file("notes.txt", "AAAAAAAAAA", "2024-01-01T00:00:00Z"),
            file("notes.txt", "DDDDDDDDDD", "2024-03-01T00:00:00Z"),
        ];
        assert_eq!(
            disambiguate(&items),
            [
                "notes ~BBBBBB.txt",
                "other.txt",
                "notes.txt",
                "notes ~DDDDDD.txt"
            ]
        );
    }

    #[test]
    fn suffixes_are_stable_and_unique() {
        // Same creation time: the ID decides. Shared prefixes grow.
        let items = [
            file("a", "xyzabc1", "2024-01-01T00:00:00Z"),
            file("a", "xyzabc2", "2024-01-01T00:00:00Z"),
            file("a", "aaa", "2024-01-01T00:00:00Z"),
        ];
        assert_eq!(disambiguate(&items), ["a ~xyzabc", "a ~xyzabc2", "a"]);

        // A suffixed name that already exists as a real name gets a longer one.
        let items = [
            file("r.pdf", "id00001", "1"),
            file("r.pdf", "id00002", "2"),
            file("r ~id0000.pdf", "zzz", "3"),
        ];
        assert_eq!(
            disambiguate(&items),
            ["r.pdf", "r ~id00002.pdf", "r ~id0000.pdf"]
        );

        let folders = [
            Candidate {
                name: "v1.2",
                id: "f1",
                created: "1",
                is_folder: true,
            },
            Candidate {
                name: "v1.2",
                id: "f2",
                created: "2",
                is_folder: true,
            },
            file(".env", "e1", "1"),
            file(".env", "e2", "2"),
        ];
        assert_eq!(
            disambiguate(&folders),
            ["v1.2", "v1.2 ~f2", ".env", ".env ~e2"]
        );
    }
}
