//! A small ZIP writer for the container kit: exactly the archives the cases
//! need, hostile ones included (any name bytes, ZIP64 records, encrypted
//! flags, lying counts).

use std::io::Write;

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (!(crc & 1)).wrapping_add(1));
        }
    }
    !crc
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Stored,
    Deflate,
}

#[derive(Default)]
pub struct ZipBuilder {
    out: Vec<u8>,
    central: Vec<u8>,
    count: u64,
    zip64: bool,
}

impl ZipBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Write ZIP64 records for every entry and the end of the directory.
    pub fn zip64() -> Self {
        ZipBuilder {
            zip64: true,
            ..Self::default()
        }
    }

    /// Bytes before the archive (a self-extracting stub).
    pub fn prefix(mut self, bytes: &[u8]) -> Self {
        self.out.extend_from_slice(bytes);
        self
    }

    pub fn file(&mut self, name: impl AsRef<[u8]>, data: &[u8], method: Method) -> &mut Self {
        self.entry(name.as_ref(), data, method, 0, false)
    }

    pub fn dir(&mut self, name: impl AsRef<[u8]>) -> &mut Self {
        self.entry(name.as_ref(), b"", Method::Stored, 0, true)
    }

    /// An entry whose general-purpose flags say "encrypted".
    pub fn encrypted(&mut self, name: impl AsRef<[u8]>, data: &[u8]) -> &mut Self {
        self.entry(name.as_ref(), data, Method::Stored, 1, false)
    }

    fn entry(
        &mut self,
        name: &[u8],
        data: &[u8],
        method: Method,
        flags: u16,
        dir: bool,
    ) -> &mut Self {
        let crc = crc32(data);
        let payload = match method {
            Method::Stored => data.to_vec(),
            Method::Deflate => {
                let mut e =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            }
        };
        let method_id: u16 = match method {
            Method::Stored => 0,
            Method::Deflate => 8,
        };
        let offset = self.out.len() as u64;
        let (date, time) = (((2024 - 1980) << 9) | (3 << 5) | 14, (12 << 11) | (30 << 5));
        let flags = flags | 0x800;
        // Local header.
        let o = &mut self.out;
        o.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        o.extend_from_slice(&45u16.to_le_bytes());
        o.extend_from_slice(&flags.to_le_bytes());
        o.extend_from_slice(&method_id.to_le_bytes());
        o.extend_from_slice(&(time as u16).to_le_bytes());
        o.extend_from_slice(&(date as u16).to_le_bytes());
        o.extend_from_slice(&crc.to_le_bytes());
        o.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        o.extend_from_slice(&(data.len() as u32).to_le_bytes());
        o.extend_from_slice(&(name.len() as u16).to_le_bytes());
        o.extend_from_slice(&0u16.to_le_bytes());
        o.extend_from_slice(name);
        o.extend_from_slice(&payload);
        // Central header.
        let mut extra = Vec::new();
        let (csize, usize_, off) = if self.zip64 {
            extra.extend_from_slice(&1u16.to_le_bytes());
            extra.extend_from_slice(&24u16.to_le_bytes());
            extra.extend_from_slice(&(data.len() as u64).to_le_bytes());
            extra.extend_from_slice(&(payload.len() as u64).to_le_bytes());
            extra.extend_from_slice(&offset.to_le_bytes());
            (u32::MAX, u32::MAX, u32::MAX)
        } else {
            (payload.len() as u32, data.len() as u32, offset as u32)
        };
        let c = &mut self.central;
        c.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        c.extend_from_slice(&((3u16 << 8) | 45).to_le_bytes());
        c.extend_from_slice(&45u16.to_le_bytes());
        c.extend_from_slice(&flags.to_le_bytes());
        c.extend_from_slice(&method_id.to_le_bytes());
        c.extend_from_slice(&(time as u16).to_le_bytes());
        c.extend_from_slice(&(date as u16).to_le_bytes());
        c.extend_from_slice(&crc.to_le_bytes());
        c.extend_from_slice(&csize.to_le_bytes());
        c.extend_from_slice(&usize_.to_le_bytes());
        c.extend_from_slice(&(name.len() as u16).to_le_bytes());
        c.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        c.extend_from_slice(&0u16.to_le_bytes());
        c.extend_from_slice(&0u16.to_le_bytes());
        c.extend_from_slice(&0u16.to_le_bytes());
        let mode: u32 = if dir { 0o040_755 } else { 0o100_644 };
        c.extend_from_slice(&(mode << 16).to_le_bytes());
        c.extend_from_slice(&off.to_le_bytes());
        c.extend_from_slice(name);
        c.extend_from_slice(&extra);
        self.count += 1;
        self
    }

    pub fn finish(self) -> Vec<u8> {
        self.finish_claiming(None)
    }

    /// Finish, with the end record claiming `entries` instead of the truth.
    pub fn finish_claiming(mut self, entries: Option<u64>) -> Vec<u8> {
        let count = entries.unwrap_or(self.count);
        let cd_offset = self.out.len() as u64;
        let cd_size = self.central.len() as u64;
        self.out.extend_from_slice(&self.central);
        let o = &mut self.out;
        if self.zip64 || count > 0xfffe {
            let rec = o.len() as u64;
            o.extend_from_slice(&0x0606_4b50u32.to_le_bytes());
            o.extend_from_slice(&44u64.to_le_bytes());
            o.extend_from_slice(&45u16.to_le_bytes());
            o.extend_from_slice(&45u16.to_le_bytes());
            o.extend_from_slice(&0u32.to_le_bytes());
            o.extend_from_slice(&0u32.to_le_bytes());
            o.extend_from_slice(&count.to_le_bytes());
            o.extend_from_slice(&count.to_le_bytes());
            o.extend_from_slice(&cd_size.to_le_bytes());
            o.extend_from_slice(&cd_offset.to_le_bytes());
            o.extend_from_slice(&0x0706_4b50u32.to_le_bytes());
            o.extend_from_slice(&0u32.to_le_bytes());
            o.extend_from_slice(&rec.to_le_bytes());
            o.extend_from_slice(&1u32.to_le_bytes());
            o.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
            o.extend_from_slice(&[0; 4]);
            o.extend_from_slice(&0xffffu16.to_le_bytes());
            o.extend_from_slice(&0xffffu16.to_le_bytes());
            o.extend_from_slice(&u32::MAX.to_le_bytes());
            o.extend_from_slice(&u32::MAX.to_le_bytes());
            o.extend_from_slice(&0u16.to_le_bytes());
        } else {
            o.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
            o.extend_from_slice(&[0; 4]);
            o.extend_from_slice(&(count as u16).to_le_bytes());
            o.extend_from_slice(&(count as u16).to_le_bytes());
            o.extend_from_slice(&(cd_size as u32).to_le_bytes());
            o.extend_from_slice(&(cd_offset as u32).to_le_bytes());
            o.extend_from_slice(&0u16.to_le_bytes());
        }
        self.out
    }
}

/// A deterministic PRNG for corpora (xorshift64*).
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }

    /// `count` random byte edits of `data`.
    pub fn mutate(&mut self, data: &[u8], count: usize) -> Vec<u8> {
        let mut out = data.to_vec();
        for _ in 0..count {
            if out.is_empty() {
                break;
            }
            let at = self.below(out.len());
            out[at] = self.next_u64() as u8;
        }
        out
    }

    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next_u64() as u8).collect()
    }
}
