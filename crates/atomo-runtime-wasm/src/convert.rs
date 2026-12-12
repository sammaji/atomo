//! Conversions between VFS entries and the WIT `atomo:core/types` records.

use atomo_vfs::{version_of, version_of_bytes, Entry, EntryKind};

use crate::bindings::{EntryFlags, FsError, Timestamp, WitEntry, WitKind};
use atomo_vfs::VfsError;

fn ts(ms: i64) -> Option<Timestamp> {
    (ms != 0).then(|| Timestamp {
        seconds: ms.div_euclid(1000),
        nanos: (ms.rem_euclid(1000) * 1_000_000) as u32,
    })
}

fn ms(t: &Option<Timestamp>) -> i64 {
    t.as_ref().map_or(0, |t| {
        t.seconds
            .saturating_mul(1000)
            .saturating_add(i64::from(t.nanos.min(999_999_999) / 1_000_000))
    })
}

/// A host entry as the guest sees it (no paths, only the name).
pub fn to_wit(e: &Entry, mime: Option<String>) -> WitEntry {
    let mut flags = EntryFlags::empty();
    for (on, f) in [
        (e.hidden, EntryFlags::HIDDEN),
        (e.readonly, EntryFlags::READONLY),
        (e.executable, EntryFlags::EXECUTABLE),
        (e.placeholder, EntryFlags::PLACEHOLDER),
    ] {
        if on {
            flags |= f;
        }
    }
    WitEntry {
        name: e.name.to_string(),
        kind: match e.kind {
            EntryKind::File => WitKind::File,
            EntryKind::Directory => WitKind::Directory,
            EntryKind::Symlink => WitKind::Symlink,
            EntryKind::Special => WitKind::Special,
        },
        flags,
        size: (e.kind == EntryKind::File).then_some(e.size),
        modified: ts(e.modified_ms),
        created: ts(e.created_ms),
        version: (e.version != 0).then(|| format!("{:016x}", e.version)),
        mime,
        symlink_target: None,
        extra: Vec::new(),
    }
}

/// A container's entry as the host keeps it: read-only. The name is still
/// untrusted: the VFS validates it. Without a version, one is derived from
/// size, time and name.
pub fn from_wit(e: WitEntry) -> Entry {
    from_wit_entry(e, false)
}

/// A guest entry as the host keeps it; `writable` says whether the provider
/// can write at all (else every entry is read-only).
pub fn from_wit_entry(e: WitEntry, writable: bool) -> Entry {
    let modified_ms = ms(&e.modified);
    let size_unknown = e.size.is_none() && matches!(e.kind, WitKind::File);
    let size = e.size.unwrap_or(0);
    let version = match &e.version {
        Some(v) => version_of_bytes(v.as_bytes()),
        None => version_of(&[
            size,
            modified_ms as u64,
            version_of_bytes(e.name.as_bytes()),
        ]),
    };
    Entry {
        kind: match e.kind {
            WitKind::File => EntryKind::File,
            WitKind::Directory => EntryKind::Directory,
            WitKind::Symlink => EntryKind::Symlink,
            WitKind::Special => EntryKind::Special,
        },
        size: if e.kind == WitKind::Directory {
            0
        } else {
            size
        },
        size_unknown,
        modified_ms,
        created_ms: ms(&e.created),
        version,
        hidden: e.flags.contains(EntryFlags::HIDDEN),
        readonly: !writable || e.flags.contains(EntryFlags::READONLY),
        executable: e.flags.contains(EntryFlags::EXECUTABLE),
        placeholder: false,
        link_to_dir: false,
        name: e.name.into(),
    }
}

pub fn fs_error(e: FsError, context: &str) -> VfsError {
    match e {
        FsError::NotFound => VfsError::NotFound(context.into()),
        FsError::AlreadyExists => VfsError::AlreadyExists(context.into()),
        FsError::PermissionDenied => VfsError::PermissionDenied(context.into()),
        FsError::NotADirectory => VfsError::NotADirectory(context.into()),
        FsError::IsADirectory => VfsError::IsADirectory(context.into()),
        FsError::NotEmpty => VfsError::NotEmpty(context.into()),
        FsError::Unsupported => VfsError::Unsupported(context.into()),
        FsError::Cancelled => VfsError::Cancelled,
        FsError::Busy => VfsError::Busy(context.into()),
        FsError::Unavailable(m) => VfsError::Unavailable(format!("{context}: {m}")),
        FsError::Io(m) => VfsError::Io(format!("{context}: {m}")),
    }
}
