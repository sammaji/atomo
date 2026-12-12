//! Entry storage: entries arrive in immutable chunks, addressed by stable ids.

use std::sync::Arc;

use atomo_protocol::rows::RowRef;
use atomo_protocol::Row;
use atomo_vfs::Entry;
use rayon::prelude::*;

use crate::collation::{Collation, Strategy};

const CHUNK_BITS: u32 = 16;
const CHUNK_MAX: usize = 1 << CHUNK_BITS;

/// The stable id of the entry at `offset` in chunk `chunk`.
pub(crate) fn entry_id(chunk: usize, offset: usize) -> u32 {
    ((chunk as u32) << CHUNK_BITS) | offset as u32
}

/// The chunk index and offset an entry id points at.
pub(crate) fn locate(id: u32) -> (usize, usize) {
    ((id >> CHUNK_BITS) as usize, (id as usize) & (CHUNK_MAX - 1))
}

/// Every entry id in `chunks`, starting at chunk index `first`.
pub(crate) fn ids_from(chunks: &[Arc<Chunk>], first: usize) -> impl Iterator<Item = u32> + '_ {
    chunks
        .iter()
        .enumerate()
        .skip(first)
        .flat_map(|(ci, chunk)| (0..chunk.entries.len()).map(move |o| entry_id(ci, o)))
}

/// One integrated batch. Entry ids are `chunk_index << 16 | offset`, stable for
/// the listing's life, so re-sorting never invalidates them.
#[derive(Clone)]
pub(crate) struct Chunk {
    pub(crate) entries: Vec<Entry>,
    /// Collation keys, concatenated (`Strategy::Keys` only).
    key_bytes: Vec<u8>,
    key_ends: Vec<u32>,
}

impl Chunk {
    pub(crate) fn build(entries: Vec<Entry>, collation: &Collation) -> Chunk {
        let mut chunk = Chunk {
            entries,
            key_bytes: Vec::new(),
            key_ends: Vec::new(),
        };
        if collation.strategy == Strategy::Keys {
            // Keys are the expensive part of loading; compute them in parallel slices.
            let parts: Vec<(Vec<u8>, Vec<u32>)> = chunk
                .entries
                .par_chunks(256)
                .map(|slice| {
                    let mut bytes = Vec::with_capacity(slice.len() * 32);
                    let mut ends = Vec::with_capacity(slice.len());
                    for e in slice {
                        collation.write_key(&e.name, &mut bytes);
                        ends.push(bytes.len() as u32);
                    }
                    (bytes, ends)
                })
                .collect();
            chunk
                .key_bytes
                .reserve(parts.iter().map(|p| p.0.len()).sum());
            for (bytes, ends) in parts {
                let base = chunk.key_bytes.len() as u32;
                chunk.key_bytes.extend_from_slice(&bytes);
                chunk.key_ends.extend(ends.into_iter().map(|e| e + base));
            }
        }
        chunk
    }

    pub(crate) fn key(&self, offset: usize) -> &[u8] {
        let start = if offset == 0 {
            0
        } else {
            self.key_ends[offset - 1] as usize
        };
        &self.key_bytes[start..self.key_ends[offset] as usize]
    }
}

/// Immutable view published to readers.
pub(crate) struct Snapshot {
    pub(crate) generation: u32,
    pub(crate) chunks: Vec<Arc<Chunk>>,
    /// Filtered and sorted entry ids: position in the view → entry id.
    pub(crate) order: Arc<Vec<u32>>,
    pub(crate) loaded: u32,
}

impl Snapshot {
    pub(crate) fn entry(&self, id: u32) -> &Entry {
        let (chunk, offset) = locate(id);
        &self.chunks[chunk].entries[offset]
    }

    pub(crate) fn row_ref(&self, id: u32) -> RowRef<'_> {
        let e = self.entry(id);
        RowRef {
            id,
            name: &e.name,
            kind: e.kind,
            size: e.size,
            modified_ms: e.modified_ms,
            hidden: e.hidden,
        }
    }

    pub(crate) fn json_row(&self, id: u32) -> Row {
        let e = self.entry(id);
        Row {
            id,
            name: e.name.to_string(),
            kind: e.kind,
            size: e.size as f64,
            modified: e.modified_ms as f64,
            hidden: e.hidden,
        }
    }
}

/// Cut a batch into chunk-sized pieces.
pub(crate) fn split(mut entries: Vec<Entry>) -> Vec<Vec<Entry>> {
    let mut out = Vec::new();
    while entries.len() > CHUNK_MAX {
        let rest = entries.split_off(CHUNK_MAX);
        out.push(entries);
        entries = rest;
    }
    out.push(entries);
    out
}
