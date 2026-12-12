//! Provider capabilities. The router, the UI and the operations engine
//! consult them rather than assuming what a provider can do.

use std::fmt;

/// A small bitset of capability flags. Names are the manifest spellings
/// (`"server-side-copy"`), see [`Capabilities::names`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Capabilities(u32);

macro_rules! caps {
    ($($(#[$doc:meta])* $konst:ident = $bit:expr, $name:literal;)*) => {
        impl Capabilities {
            $($(#[$doc])* pub const $konst: Capabilities = Capabilities(1 << $bit);)*

            const TABLE: &'static [(Capabilities, &'static str)] = &[$((Capabilities::$konst, $name)),*];
        }
    };
}

caps! {
    /// Create, write and delete entries.
    WRITE = 0, "write";
    /// Rename/move within the provider.
    RENAME = 1, "rename";
    /// `copy` runs inside the provider (clone, reflink, server-side copy).
    SERVER_SIDE_COPY = 2, "server-side-copy";
    /// Native change notifications (`watch`).
    WATCH = 3, "watch";
    /// Reads at an offset are cheap (no streaming from the start).
    RANDOM_ACCESS = 4, "random-access";
    /// `trash` and `restore`.
    TRASH = 5, "trash";
    SYMLINKS = 6, "symlinks";
    POSIX_PERMISSIONS = 7, "posix-permissions";
    XATTRS = 8, "xattrs";
    /// Names differing only in case are the same entry.
    CASE_INSENSITIVE = 9, "case-insensitive";
    /// The provider keeps file versions (snapshots, object versions).
    VERSIONS = 10, "versions";
    NATIVE_SEARCH = 11, "native-search";
    NATIVE_THUMBNAILS = 12, "native-thumbnails";
    /// `disk_usage` (free space) is available.
    DISK_USAGE = 13, "disk-usage";
}

impl Capabilities {
    pub const NONE: Capabilities = Capabilities(0);

    pub const fn union(self, other: Capabilities) -> Capabilities {
        Capabilities(self.0 | other.0)
    }

    pub const fn contains(self, other: Capabilities) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn without(self, other: Capabilities) -> Capabilities {
        Capabilities(self.0 & !other.0)
    }

    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Manifest spellings of the set flags, in table order.
    pub fn names(self) -> Vec<&'static str> {
        Self::TABLE
            .iter()
            .filter(|(c, _)| self.contains(*c))
            .map(|(_, n)| *n)
            .collect()
    }

    /// Parse manifest spellings; unknown names are ignored (forward compatible).
    pub fn from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Capabilities {
        names.into_iter().fold(Capabilities::NONE, |acc, n| {
            Self::TABLE
                .iter()
                .find(|(_, name)| *name == n)
                .map_or(acc, |(c, _)| acc | *c)
        })
    }
}

impl std::ops::BitOr for Capabilities {
    type Output = Capabilities;
    fn bitor(self, rhs: Capabilities) -> Capabilities {
        self.union(rhs)
    }
}

impl std::ops::BitOrAssign for Capabilities {
    fn bitor_assign(&mut self, rhs: Capabilities) {
        *self = self.union(rhs);
    }
}

impl fmt::Debug for Capabilities {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.names()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_roundtrip() {
        let c = Capabilities::WRITE | Capabilities::SERVER_SIDE_COPY | Capabilities::TRASH;
        assert_eq!(c.names(), ["write", "server-side-copy", "trash"]);
        assert_eq!(Capabilities::from_names(c.names()), c);
        assert_eq!(
            Capabilities::from_names(["nope", "watch"]),
            Capabilities::WATCH
        );
        assert!(c.contains(Capabilities::WRITE | Capabilities::TRASH));
        assert!(!c.contains(Capabilities::WATCH));
        assert_eq!(
            c.without(Capabilities::TRASH).names(),
            ["write", "server-side-copy"]
        );
    }
}
