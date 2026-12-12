//! `atomo.archive` (guest): ZIP archives browsed as read-only folders.
//!
//! Built as a WASM component even though it is first-party, because parsing
//! untrusted archives is what the sandbox is for. The format code
//! ([`zipfs`]) is plain Rust over range reads; this file binds it to the
//! `atomo:vfs/container-provider` world. Only the archive's index is kept in
//! memory; entry data is read from the outer file through the host's blob.

pub mod zipfs;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use atomo_plugin::container::{
    Archive, ArchiveImpl, Blob, Container, Entries, EntriesImpl, Entry, EntryFlags, FsError,
    Timestamp,
};
use zipfs::{Kind, Limits, NodeId, RangeRead, ZipArchive, ZipError};

struct BlobSrc {
    blob: Blob,
    size: u64,
}

impl RangeRead for BlobSrc {
    fn size(&self) -> u64 {
        self.size
    }
    fn read_at(&self, offset: u64, len: u32) -> std::io::Result<Vec<u8>> {
        self.blob
            .read_at(offset, len)
            .map_err(|e| std::io::Error::other(e.to_string()))
    }
}

type Zip = ZipArchive<Rc<BlobSrc>>;

fn fs_error(e: ZipError) -> FsError {
    match e {
        ZipError::NotFound => FsError::NotFound,
        ZipError::IsADirectory => FsError::IsADirectory,
        ZipError::NotADirectory => FsError::NotADirectory,
        ZipError::Encrypted | ZipError::UnsupportedMethod(_) => FsError::Unsupported,
        other => FsError::Io(other.to_string()),
    }
}

fn entry(zip: &Zip, id: NodeId) -> Entry {
    let node = zip.node(id);
    let mut flags = EntryFlags::READONLY;
    if node.executable {
        flags |= EntryFlags::EXECUTABLE;
    }
    let modified = node.mtime.map(|s| Timestamp {
        seconds: s,
        nanos: 0,
    });
    match &node.kind {
        Kind::Dir(_) => Entry {
            modified,
            flags,
            ..Entry::dir(&*node.name)
        },
        Kind::File(m) => Entry {
            modified,
            flags,
            version: Some(hex16(
                (u64::from(m.crc) << 32) ^ m.size.rotate_left(17) ^ u64::from(m.index),
            )),
            ..Entry::file(&*node.name, m.size)
        },
    }
}

/// 16 hex digits without `format!` (called for every listed entry).
fn hex16(v: u64) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = HEX[((v >> (60 - i * 4)) & 0xf) as usize];
    }
    String::from_utf8(out.to_vec()).unwrap_or_default()
}

pub struct ZipContainer;

pub struct OpenArchive {
    zip: Rc<RefCell<Zip>>,
}

pub struct Listing {
    zip: Rc<RefCell<Zip>>,
    dir: NodeId,
    next: Cell<usize>,
}

impl Container for ZipContainer {
    type Archive = OpenArchive;
    type Entries = Listing;

    fn open(outer: Blob) -> Result<Archive, FsError> {
        let size = outer.size().ok_or(FsError::Unsupported)?;
        let src = Rc::new(BlobSrc { blob: outer, size });
        let zip = ZipArchive::open(src, &Limits::default()).map_err(fs_error)?;
        Ok(Archive::new(OpenArchive {
            zip: Rc::new(RefCell::new(zip)),
        }))
    }
}

impl ArchiveImpl for OpenArchive {
    fn list(&self, inner_dir: String) -> Result<Entries, FsError> {
        let zip = self.zip.borrow();
        let dir = zip.lookup(&inner_dir).map_err(fs_error)?;
        zip.children(dir).map_err(fs_error)?;
        Ok(Entries::new(Listing {
            zip: self.zip.clone(),
            dir,
            next: Cell::new(0),
        }))
    }

    fn stat(&self, inner_path: String) -> Result<Entry, FsError> {
        let zip = self.zip.borrow();
        let id = zip.lookup(&inner_path).map_err(fs_error)?;
        Ok(entry(&zip, id))
    }

    fn read(&self, inner_path: String, offset: u64, len: u32) -> Result<Vec<u8>, FsError> {
        let mut zip = self.zip.borrow_mut();
        let id = zip.lookup(&inner_path).map_err(fs_error)?;
        zip.read(id, offset, len).map_err(fs_error)
    }
}

impl EntriesImpl for Listing {
    fn next(&self, max: u32) -> Result<Vec<Entry>, FsError> {
        let zip = self.zip.borrow();
        let children = zip.children(self.dir).map_err(fs_error)?;
        let start = self.next.get().min(children.len());
        let end = start.saturating_add(max as usize).min(children.len());
        self.next.set(end);
        Ok(children[start..end]
            .iter()
            .map(|&id| entry(&zip, id))
            .collect())
    }
}

#[cfg(target_arch = "wasm32")]
atomo_plugin::container::export!(ZipContainer);
