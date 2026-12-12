//! The entry: a provider's metadata record for one resource.

pub use atomo_protocol::EntryKind;

/// One resource's metadata, as listed or stat'ed.
///
/// Listings keep up to a million of these in memory, so the record stays flat
/// (about 56 bytes plus the name): no maps, no per-entry allocations besides
/// the name. Rarely needed data (symlink targets, MIME, provider extras) is
/// fetched on demand ([`crate::Vfs::read_link`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    /// The name inside its parent. Empty only for a root.
    pub name: Box<str>,
    /// `lstat` semantics: a symlink is reported as [`EntryKind::Symlink`].
    pub kind: EntryKind,
    /// Bytes; 0 for directories and when unknown.
    pub size: u64,
    /// The provider doesn't know the size until the content is read (e.g. a
    /// document exported on download). `size` is then 0 and must not be used
    /// to verify a copy.
    pub size_unknown: bool,
    /// Unix epoch milliseconds; 0 if unknown.
    pub modified_ms: i64,
    /// Unix epoch milliseconds; 0 if unknown (or not tracked by the provider).
    pub created_ms: i64,
    /// Cheap change identity: equal versions mean "same content and metadata"
    /// to every cache and conflict check. Local files hash device, inode, size
    /// and mtime; remote providers hash their ETag ([`version_of_bytes`]).
    /// 0 means unknown: never equal to anything for caching purposes.
    pub version: u64,
    pub hidden: bool,
    pub readonly: bool,
    /// A regular file with an execute bit (POSIX), or an executable type.
    pub executable: bool,
    /// The content is not local (a cloud placeholder / dataless file): reading
    /// it may be slow or trigger a download.
    pub placeholder: bool,
    /// For symlinks: the target resolves to a directory (navigable).
    pub link_to_dir: bool,
}

impl Entry {
    pub fn new(name: impl Into<Box<str>>, kind: EntryKind) -> Self {
        Self {
            name: name.into(),
            kind,
            ..Default::default()
        }
    }

    pub fn file(name: impl Into<Box<str>>, size: u64) -> Self {
        Self {
            size,
            ..Self::new(name, EntryKind::File)
        }
    }

    pub fn dir(name: impl Into<Box<str>>) -> Self {
        Self::new(name, EntryKind::Directory)
    }

    pub fn is_dir(&self) -> bool {
        self.kind == EntryKind::Directory
    }

    /// A directory, or a symlink to one: something navigation can enter.
    pub fn is_navigable(&self) -> bool {
        self.is_dir() || (self.kind == EntryKind::Symlink && self.link_to_dir)
    }
}

/// A stable 64-bit mix of `parts` (splitmix64 chained). Stable across builds
/// and platforms, so versions can be persisted in on-disk caches.
pub fn version_of(parts: &[u64]) -> u64 {
    let mut h = 0x243f_6a88_85a3_08d3u64;
    for &p in parts {
        h = mix(h ^ p);
    }
    // 0 is reserved for "unknown".
    h.max(1)
}

/// [`version_of`] for opaque tokens such as HTTP ETags (FNV-1a, then mixed).
pub fn version_of_bytes(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    version_of(&[h])
}

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_stable_and_nonzero() {
        assert_eq!(version_of(&[1, 2, 3]), version_of(&[1, 2, 3]));
        assert_ne!(version_of(&[1, 2, 3]), version_of(&[1, 2, 4]));
        assert_ne!(version_of(&[]), 0);
        assert_eq!(version_of_bytes(b"\"etag\""), version_of_bytes(b"\"etag\""));
        // Pinned: persisted caches depend on this never changing.
        assert_eq!(version_of(&[42]), 0x64d9_10c6_f79a_9e85);
    }

    #[test]
    fn entry_stays_small() {
        assert!(
            std::mem::size_of::<Entry>() <= 56,
            "{}",
            std::mem::size_of::<Entry>()
        );
    }
}
