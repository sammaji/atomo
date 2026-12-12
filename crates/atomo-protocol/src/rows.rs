//! Binary encoding of a row window, returned by `listing_rows` as a raw IPC
//! body: windows are requested on every scroll, and JSON would dominate the cost.
//!
//! Little-endian. Decoded by `packages/shell/src/protocol/rows.ts`; keep in sync.
//!
//! ```text
//! header  u32 magic "AR01" | u32 generation | u32 total | u32 start | u32 count
//! row     u32 id | u8 kind | u8 flags (bit0 hidden) | u16 name_len
//!         f64 size | f64 modified_ms | name_len bytes UTF-8
//! ```

use crate::EntryKind;

pub const MAGIC: u32 = u32::from_le_bytes(*b"AR01");
pub const HEADER_LEN: usize = 20;
pub const ROW_FIXED_LEN: usize = 4 + 1 + 1 + 2 + 8 + 8;

pub const FLAG_HIDDEN: u8 = 1;

/// A borrowed row, so encoding never clones names.
#[derive(Debug, Clone, Copy)]
pub struct RowRef<'a> {
    pub id: u32,
    pub name: &'a str,
    pub kind: EntryKind,
    pub size: u64,
    pub modified_ms: i64,
    pub hidden: bool,
}

pub fn encode<'a>(generation: u32, total: u32, start: u32, rows: &[RowRef<'a>]) -> Vec<u8> {
    let names: usize = rows
        .iter()
        .map(|r| r.name.len().min(u16::MAX as usize))
        .sum();
    let mut out = Vec::with_capacity(HEADER_LEN + rows.len() * ROW_FIXED_LEN + names);
    out.extend_from_slice(&MAGIC.to_le_bytes());
    out.extend_from_slice(&generation.to_le_bytes());
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&(rows.len() as u32).to_le_bytes());
    for r in rows {
        let name = truncate_utf8(r.name, u16::MAX as usize);
        out.extend_from_slice(&r.id.to_le_bytes());
        out.push(r.kind as u8);
        out.push(if r.hidden { FLAG_HIDDEN } else { 0 });
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&(r.size as f64).to_le_bytes());
        out.extend_from_slice(&(r.modified_ms as f64).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
    }
    out
}

fn truncate_utf8(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// A decoded window (used by tests).
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub generation: u32,
    pub total: u32,
    pub start: u32,
    pub rows: Vec<crate::Row>,
}

pub fn decode(buf: &[u8]) -> Option<Window> {
    let u32_at = |o: usize| {
        buf.get(o..o + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    if u32_at(0)? != MAGIC {
        return None;
    }
    let (generation, total, start, count) = (u32_at(4)?, u32_at(8)?, u32_at(12)?, u32_at(16)?);
    let mut rows = Vec::with_capacity(count as usize);
    let mut o = HEADER_LEN;
    for _ in 0..count {
        let id = u32_at(o)?;
        let kind = EntryKind::from_u8(*buf.get(o + 4)?);
        let flags = *buf.get(o + 5)?;
        let name_len = u16::from_le_bytes(buf.get(o + 6..o + 8)?.try_into().unwrap()) as usize;
        let size = f64::from_le_bytes(buf.get(o + 8..o + 16)?.try_into().unwrap());
        let modified = f64::from_le_bytes(buf.get(o + 16..o + 24)?.try_into().unwrap());
        o += ROW_FIXED_LEN;
        let name = std::str::from_utf8(buf.get(o..o + name_len)?)
            .ok()?
            .to_owned();
        o += name_len;
        rows.push(crate::Row {
            id,
            name,
            kind,
            size,
            modified,
            hidden: flags & FLAG_HIDDEN != 0,
        });
    }
    Some(Window {
        generation,
        total,
        start,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let rows = [
            RowRef {
                id: 7,
                name: "a.txt",
                kind: EntryKind::File,
                size: 1234,
                modified_ms: 1_700_000_000_000,
                hidden: false,
            },
            RowRef {
                id: 9,
                name: "Ünïcødé dir",
                kind: EntryKind::Directory,
                size: 0,
                modified_ms: 0,
                hidden: true,
            },
        ];
        let w = decode(&encode(5, 100, 40, &rows)).unwrap();
        assert_eq!((w.generation, w.total, w.start), (5, 100, 40));
        assert_eq!(w.rows.len(), 2);
        assert_eq!(w.rows[0].name, "a.txt");
        assert_eq!(w.rows[0].size, 1234.0);
        assert_eq!(w.rows[1].name, "Ünïcødé dir");
        assert_eq!(w.rows[1].kind, EntryKind::Directory);
        assert!(w.rows[1].hidden);
    }

    /// Writes the window the TS decoder test (`packages/shell/src/protocol/rows.test.ts`)
    /// decodes, so the two implementations are checked against each other.
    #[test]
    fn fixture_for_typescript() {
        let rows = [
            RowRef {
                id: 7,
                name: "a.txt",
                kind: EntryKind::File,
                size: 1234,
                modified_ms: 1_700_000_000_000,
                hidden: false,
            },
            RowRef {
                id: 65_537,
                name: "Ünïcødé 日本 dir",
                kind: EntryKind::Directory,
                size: 0,
                modified_ms: 0,
                hidden: true,
            },
            RowRef {
                id: 3,
                name: "big.iso",
                kind: EntryKind::Symlink,
                size: 5_000_000_000,
                modified_ms: -1000,
                hidden: false,
            },
        ];
        let dir = std::env::var("TS_RS_EXPORT_DIR").unwrap_or_else(|_| "bindings".into());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            format!("{dir}/rows-fixture.bin"),
            encode(42, 1000, 10, &rows),
        )
        .unwrap();
    }

    #[test]
    fn truncates_on_char_boundary() {
        let long = "é".repeat(40_000); // 80k bytes
        let rows = [RowRef {
            id: 1,
            name: &long,
            kind: EntryKind::File,
            size: 0,
            modified_ms: 0,
            hidden: false,
        }];
        let w = decode(&encode(0, 1, 0, &rows)).unwrap();
        assert!(w.rows[0].name.len() <= u16::MAX as usize);
    }
}
