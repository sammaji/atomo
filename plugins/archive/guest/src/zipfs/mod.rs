//! ZIP as a read-only tree over range reads (a subset of APPNOTE 6.3.10).
//!
//! Listing reads only the central directory, never local headers or the
//! whole file; an entry's local header is read when the entry is opened.
//! ZIP64, prepended data (self-extracting archives), implied directories,
//! UTF-8 / CP437 names and extended timestamps are handled; stored and
//! deflated entries can be read, encrypted entries and other methods fail
//! with a typed error. Limits are checked before allocating.
//!
//! Names are reported as stored (split on `/`): hostile ones (`..`, names
//! with `\`, control characters) are *not* sanitized here. The host's VFS
//! validates every name and drops invalid entries, which is what prevents
//! Zip Slip, and canonical URIs can never address them.

mod error;
mod format;
mod source;

use std::collections::HashMap;
use std::io::{self, Read};

pub use error::{Result, ZipError};
pub use format::{dos_time, Method};
pub use source::{RangeRead, SrcReader};

use format::{data_start, find_eocd, read_central_entry, CentralEntry};
use source::CHUNK;

/// Index of a node in an archive's tree.
pub type NodeId = u32;

/// The root's node index.
pub const ROOT: NodeId = 0;

#[derive(Debug, Clone)]
pub struct Limits {
    pub max_entries: u64,
    pub max_central_directory: u64,
    pub max_name: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_entries: 1_000_000,
            max_central_directory: 256 << 20,
            max_name: 4096,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileMeta {
    pub method: Method,
    pub encrypted: bool,
    pub crc: u32,
    pub compressed: u64,
    pub size: u64,
    pub header_offset: u64,
    /// Position in the central directory.
    pub index: u32,
}

#[derive(Debug, Clone)]
pub enum Kind {
    Dir(Vec<NodeId>),
    File(FileMeta),
}

#[derive(Debug, Clone)]
pub struct Node {
    pub name: Box<str>,
    /// Seconds since the epoch (DOS times are taken as UTC).
    pub mtime: Option<i64>,
    pub kind: Kind,
    /// Executable bit from Unix attributes.
    pub executable: bool,
}

/// An opened archive: the tree, and the source to read entries from.
pub struct ZipArchive<S: RangeRead + Clone> {
    src: S,
    nodes: Vec<Node>,
    /// Full path (`/a/b`, as stored) → node.
    paths: HashMap<Box<str>, NodeId>,
    /// Added to every stored offset (data prepended to the archive).
    base: u64,
    stream: Option<Stream<S>>,
}

/// The deflate stream of the entry read last, kept so sequential reads
/// don't decompress from the start each time.
struct Stream<S: RangeRead + Clone> {
    node: NodeId,
    pos: u64,
    decoder: io::Take<flate2::read::DeflateDecoder<SrcReader<S>>>,
}

impl<S: RangeRead + Clone + 'static> ZipArchive<S> {
    pub fn open(src: S, limits: &Limits) -> Result<Self> {
        let e = find_eocd(&src)?;
        if e.entries > limits.max_entries {
            return Err(ZipError::TooLarge(format!(
                "{} entries (limit {})",
                e.entries, limits.max_entries
            )));
        }
        if e.cd_size > limits.max_central_directory {
            return Err(ZipError::TooLarge(format!(
                "central directory of {} bytes",
                e.cd_size
            )));
        }
        // Data prepended to the archive shifts every offset.
        let base = e
            .cd_end
            .checked_sub(e.cd_offset.saturating_add(e.cd_size))
            .ok_or_else(|| {
                ZipError::Truncated("central directory runs past its end record".into())
            })?;
        let mut zip = ZipArchive {
            src: src.clone(),
            nodes: vec![Node {
                name: "".into(),
                mtime: None,
                kind: Kind::Dir(Vec::new()),
                executable: false,
            }],
            paths: HashMap::new(),
            base,
            stream: None,
        };
        zip.paths.insert("/".into(), ROOT);
        let start = base + e.cd_offset;
        let mut r = io::BufReader::with_capacity(
            CHUNK as usize,
            SrcReader::new(src, start, start + e.cd_size),
        );
        for index in 0..e.entries {
            let entry = read_central_entry(&mut r, index, limits.max_name)?;
            zip.insert(entry, index as u32);
        }
        Ok(zip)
    }

    fn insert(&mut self, entry: CentralEntry, index: u32) {
        let is_dir = entry.name.ends_with('/');
        let segs: Vec<&str> = entry
            .name
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        let Some((last, dirs)) = segs.split_last() else {
            return;
        };
        let mut parent = ROOT;
        let mut path = String::new();
        for d in dirs {
            path.push('/');
            path.push_str(d);
            parent = match self.paths.get(path.as_str()) {
                Some(&n) if matches!(self.nodes[n as usize].kind, Kind::Dir(_)) => n,
                // A file is in the way: the later entry is unreachable.
                Some(_) => return,
                None => self.add(parent, &path, d, Kind::Dir(Vec::new()), None, false),
            };
        }
        path.push('/');
        path.push_str(last);
        match self.paths.get(path.as_str()) {
            // An explicit directory entry after an implied one: keep its time.
            Some(&n) if is_dir => {
                if let Kind::Dir(_) = self.nodes[n as usize].kind {
                    self.nodes[n as usize].mtime = entry.mtime;
                }
            }
            // Duplicates: the first entry wins.
            Some(_) => {}
            None => {
                let kind = if is_dir {
                    Kind::Dir(Vec::new())
                } else {
                    Kind::File(FileMeta {
                        method: entry.method,
                        encrypted: entry.encrypted,
                        crc: entry.crc,
                        compressed: entry.compressed,
                        size: entry.size,
                        header_offset: entry.header_offset,
                        index,
                    })
                };
                self.add(parent, &path, last, kind, entry.mtime, entry.executable);
            }
        }
    }

    fn add(
        &mut self,
        parent: NodeId,
        path: &str,
        name: &str,
        kind: Kind,
        mtime: Option<i64>,
        executable: bool,
    ) -> NodeId {
        let id = self.nodes.len() as NodeId;
        self.nodes.push(Node {
            name: name.into(),
            mtime,
            kind,
            executable,
        });
        if let Kind::Dir(children) = &mut self.nodes[parent as usize].kind {
            children.push(id);
        }
        self.paths.insert(path.into(), id);
        id
    }

    /// Entries (files and directories, implied ones included).
    pub fn len(&self) -> usize {
        self.nodes.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    /// The node at an inner path (`/` is the root).
    pub fn lookup(&self, path: &str) -> Result<NodeId> {
        let trimmed = path.trim_end_matches('/');
        let key = if trimmed.is_empty() { "/" } else { trimmed };
        self.paths.get(key).copied().ok_or(ZipError::NotFound)
    }

    pub fn children(&self, dir: NodeId) -> Result<&[NodeId]> {
        match &self.nodes[dir as usize].kind {
            Kind::Dir(c) => Ok(c),
            Kind::File(_) => Err(ZipError::NotADirectory),
        }
    }

    /// Up to `len` bytes of a file entry at `offset`. Sequential reads
    /// continue one decompression stream; a backwards seek restarts it.
    pub fn read(&mut self, id: NodeId, offset: u64, len: u32) -> Result<Vec<u8>> {
        let meta = match &self.nodes[id as usize].kind {
            Kind::File(m) => m.clone(),
            Kind::Dir(_) => return Err(ZipError::IsADirectory),
        };
        if meta.encrypted {
            return Err(ZipError::Encrypted);
        }
        if offset >= meta.size || len == 0 {
            return Ok(Vec::new());
        }
        let want = u64::from(len).min(meta.size - offset) as usize;
        match meta.method {
            Method::Stored => {
                let start = data_start(&self.src, self.base + meta.header_offset)?;
                Ok(self.src.read_at(start + offset, want as u32)?)
            }
            Method::Deflated => self.read_deflated(id, &meta, offset, want),
            Method::Other(code) => Err(ZipError::UnsupportedMethod(code)),
        }
    }

    fn read_deflated(
        &mut self,
        id: NodeId,
        meta: &FileMeta,
        offset: u64,
        want: usize,
    ) -> Result<Vec<u8>> {
        let reuse = self
            .stream
            .as_ref()
            .is_some_and(|s| s.node == id && s.pos <= offset);
        if !reuse {
            let start = data_start(&self.src, self.base + meta.header_offset)?;
            let raw = SrcReader::new(self.src.clone(), start, start + meta.compressed);
            let decoder = flate2::read::DeflateDecoder::new(raw).take(meta.size);
            self.stream = Some(Stream {
                node: id,
                pos: 0,
                decoder,
            });
        }
        let s = self.stream.as_mut().expect("stream was just set");
        if s.pos < offset {
            let skipped = io::copy(&mut (&mut s.decoder).take(offset - s.pos), &mut io::sink())?;
            s.pos += skipped;
            if s.pos < offset {
                return Ok(Vec::new());
            }
        }
        let mut out = vec![0u8; want];
        let mut filled = 0;
        while filled < want {
            let n = s
                .decoder
                .read(&mut out[filled..])
                .map_err(|e| match e.kind() {
                    io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData => {
                        ZipError::Truncated(format!("corrupt deflate data: {e}"))
                    }
                    _ => ZipError::from(e),
                })?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        out.truncate(filled);
        s.pos += filled as u64;
        if filled < want && s.pos < meta.size {
            return Err(ZipError::Truncated("entry data ends early".into()));
        }
        Ok(out)
    }
}
