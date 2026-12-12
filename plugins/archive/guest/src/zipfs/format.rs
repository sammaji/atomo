//! Parsing of ZIP records: the end of central directory (plain and ZIP64),
//! central directory headers with their extra fields, and local headers.

use std::io::Read;

use super::source::{read_exact, RangeRead};
use super::{Result, ZipError};

const EOCD_SIG: u32 = 0x0605_4b50;
const EOCD_LEN: usize = 22;
const ZIP64_LOCATOR_SIG: u32 = 0x0706_4b50;
const ZIP64_LOCATOR_LEN: u64 = 20;
const ZIP64_EOCD_SIG: u32 = 0x0606_4b50;
const ZIP64_EOCD_LEN: u32 = 56;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const CENTRAL_LEN: usize = 46;
const LOCAL_SIG: u32 = 0x0403_4b50;
const LOCAL_LEN: u32 = 30;

const EXTRA_ZIP64: u16 = 0x0001;
const EXTRA_TIMESTAMP: u16 = 0x5455;
const EXTRA_UNICODE_PATH: u16 = 0x7075;

const FLAG_ENCRYPTED: u16 = 1;
const FLAG_UTF8: u16 = 0x800;
const MADE_BY_UNIX: u8 = 3;

pub(crate) fn u16le(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
pub(crate) fn u32le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
pub(crate) fn u64le(b: &[u8], at: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(a)
}

/// How an entry's data is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Stored,
    Deflated,
    Other(u16),
}

impl From<u16> for Method {
    fn from(code: u16) -> Self {
        match code {
            0 => Method::Stored,
            8 => Method::Deflated,
            other => Method::Other(other),
        }
    }
}

/// The end of central directory, ZIP64 values applied.
pub(crate) struct Eocd {
    pub entries: u64,
    pub cd_size: u64,
    pub cd_offset: u64,
    /// Where the (ZIP64) end record starts: the central directory ends here.
    pub cd_end: u64,
}

pub(crate) fn find_eocd<S: RangeRead>(src: &S) -> Result<Eocd> {
    let size = src.size();
    if size < EOCD_LEN as u64 {
        return Err(ZipError::NotZip(format!("{size} bytes is too small")));
    }
    // The record sits at the end, followed by a comment of up to 64 KiB.
    let tail_len = size.min(EOCD_LEN as u64 + 65_535) as u32;
    let tail_at = size - u64::from(tail_len);
    let tail = read_exact(src, tail_at, tail_len)?;
    let pos = (0..=tail.len() - EOCD_LEN)
        .rev()
        .find(|&i| {
            u32le(&tail, i) == EOCD_SIG
                && i + EOCD_LEN + u16le(&tail, i + 20) as usize <= tail.len()
        })
        .ok_or_else(|| ZipError::NotZip("no end of central directory record".into()))?;
    let eocd_at = tail_at + pos as u64;
    let mut e = Eocd {
        entries: u64::from(u16le(&tail, pos + 10)),
        cd_size: u64::from(u32le(&tail, pos + 12)),
        cd_offset: u64::from(u32le(&tail, pos + 16)),
        cd_end: eocd_at,
    };
    let needs64 = e.entries == 0xffff || e.cd_size == 0xffff_ffff || e.cd_offset == 0xffff_ffff;
    if eocd_at >= ZIP64_LOCATOR_LEN {
        let loc = read_exact(src, eocd_at - ZIP64_LOCATOR_LEN, ZIP64_LOCATOR_LEN as u32)?;
        if u32le(&loc, 0) == ZIP64_LOCATOR_SIG {
            let rec_at = u64le(&loc, 8).min(size.saturating_sub(u64::from(ZIP64_EOCD_LEN)));
            let rec = read_exact(src, rec_at, ZIP64_EOCD_LEN)?;
            if u32le(&rec, 0) != ZIP64_EOCD_SIG {
                return Err(ZipError::Truncated("bad ZIP64 end record".into()));
            }
            e.entries = u64le(&rec, 32);
            e.cd_size = u64le(&rec, 40);
            e.cd_offset = u64le(&rec, 48);
            e.cd_end = rec_at;
        } else if needs64 {
            return Err(ZipError::Truncated("ZIP64 locator missing".into()));
        }
    }
    Ok(e)
}

/// One central directory record, decoded.
pub(crate) struct CentralEntry {
    /// As stored; ends with `/` for directories.
    pub name: String,
    pub method: Method,
    pub encrypted: bool,
    pub crc: u32,
    pub compressed: u64,
    pub size: u64,
    pub header_offset: u64,
    pub mtime: Option<i64>,
    pub executable: bool,
}

/// Reads the next central directory record (`index` is only for errors).
pub(crate) fn read_central_entry(
    r: &mut impl Read,
    index: u64,
    max_name: usize,
) -> Result<CentralEntry> {
    let mut fixed = [0u8; CENTRAL_LEN];
    r.read_exact(&mut fixed)?;
    if u32le(&fixed, 0) != CENTRAL_SIG {
        return Err(ZipError::Truncated(format!("bad central header #{index}")));
    }
    let made_by = fixed[5];
    let flags = u16le(&fixed, 8);
    let method = Method::from(u16le(&fixed, 10));
    let (time, date) = (u16le(&fixed, 12), u16le(&fixed, 14));
    let crc = u32le(&fixed, 16);
    let mut compressed = u64::from(u32le(&fixed, 20));
    let mut size = u64::from(u32le(&fixed, 24));
    let name_len = u16le(&fixed, 28) as usize;
    let extra_len = u16le(&fixed, 30) as usize;
    let comment_len = u16le(&fixed, 32) as usize;
    let external = u32le(&fixed, 38);
    let mut header_offset = u64::from(u32le(&fixed, 42));
    if name_len > max_name {
        return Err(ZipError::TooLarge(format!("a name of {name_len} bytes")));
    }
    let mut var = vec![0u8; name_len + extra_len + comment_len];
    r.read_exact(&mut var)?;
    let raw_name = &var[..name_len];
    let extra = &var[name_len..name_len + extra_len];
    let mut mtime = dos_time(date, time);
    let mut unicode_name = None;
    let mut at = 0;
    while at + 4 <= extra.len() {
        let id = u16le(extra, at);
        let len = u16le(extra, at + 2) as usize;
        let Some(data) = extra.get(at + 4..at + 4 + len) else {
            break;
        };
        match id {
            // Only the fields saturated in the fixed header are present, in this order.
            EXTRA_ZIP64 => {
                let mut p = 0;
                let mut next = |v: &mut u64| {
                    if *v == 0xffff_ffff && p + 8 <= data.len() {
                        *v = u64le(data, p);
                        p += 8;
                    }
                };
                next(&mut size);
                next(&mut compressed);
                next(&mut header_offset);
            }
            EXTRA_TIMESTAMP if data.len() >= 5 && data[0] & 1 == 1 => {
                mtime = Some(i64::from(u32le(data, 1) as i32));
            }
            EXTRA_UNICODE_PATH if data.len() >= 5 && data[0] == 1 => {
                if let Ok(s) = std::str::from_utf8(&data[5..]) {
                    unicode_name = Some(s.to_owned());
                }
            }
            _ => {}
        }
        at += 4 + len;
    }
    let name = match unicode_name {
        Some(n) => n,
        None if flags & FLAG_UTF8 != 0 => String::from_utf8_lossy(raw_name).into_owned(),
        None => match std::str::from_utf8(raw_name) {
            Ok(s) => s.to_owned(),
            Err(_) => cp437(raw_name),
        },
    };
    let unix_mode = (made_by == MADE_BY_UNIX).then_some(external >> 16);
    Ok(CentralEntry {
        name,
        method,
        encrypted: flags & FLAG_ENCRYPTED != 0,
        crc,
        compressed,
        size,
        header_offset,
        mtime,
        executable: unix_mode.is_some_and(|m| m & 0o111 != 0),
    })
}

/// Where an entry's data starts, given the offset of its local header.
pub(crate) fn data_start<S: RangeRead>(src: &S, header_at: u64) -> Result<u64> {
    let h = read_exact(src, header_at, LOCAL_LEN)?;
    if u32le(&h, 0) != LOCAL_SIG {
        return Err(ZipError::Truncated("bad local header".into()));
    }
    Ok(header_at + u64::from(LOCAL_LEN) + u64::from(u16le(&h, 26)) + u64::from(u16le(&h, 28)))
}

/// DOS date and time → Unix seconds (UTC); `None` when zero or invalid.
pub fn dos_time(date: u16, time: u16) -> Option<i64> {
    if date == 0 {
        return None;
    }
    let year = 1980 + i64::from(date >> 9);
    let month = i64::from((date >> 5) & 0xf);
    let day = i64::from(date & 0x1f);
    let (h, m, s) = (
        i64::from(time >> 11),
        i64::from((time >> 5) & 0x3f),
        i64::from((time & 0x1f) * 2),
    );
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || h > 23 || m > 59 || s > 59 {
        return None;
    }
    // Days from civil (Howard Hinnant).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + m * 60 + s)
}

/// CP437 → Unicode, for names stored without the UTF-8 flag.
fn cp437(bytes: &[u8]) -> String {
    const HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";
    let high: Vec<char> = HIGH.chars().collect();
    bytes
        .iter()
        .map(|&b| {
            if b < 0x80 {
                b as char
            } else {
                high[(b - 0x80) as usize]
            }
        })
        .collect()
}
