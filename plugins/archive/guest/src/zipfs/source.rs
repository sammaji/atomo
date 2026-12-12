use std::io::{self, Read};

use super::{Result, ZipError};

/// Random-access bytes (the blob of the outer file).
pub trait RangeRead {
    fn size(&self) -> u64;
    /// Up to `len` bytes at `offset`; fewer at the end.
    fn read_at(&self, offset: u64, len: u32) -> io::Result<Vec<u8>>;
}

impl<T: RangeRead + ?Sized> RangeRead for std::rc::Rc<T> {
    fn size(&self) -> u64 {
        (**self).size()
    }
    fn read_at(&self, offset: u64, len: u32) -> io::Result<Vec<u8>> {
        (**self).read_at(offset, len)
    }
}

impl<T: RangeRead + ?Sized> RangeRead for std::sync::Arc<T> {
    fn size(&self) -> u64 {
        (**self).size()
    }
    fn read_at(&self, offset: u64, len: u32) -> io::Result<Vec<u8>> {
        (**self).read_at(offset, len)
    }
}

/// Size of each range read issued by [`SrcReader`].
pub(crate) const CHUNK: u32 = 256 << 10;

/// Buffered `Read` over the byte range `pos..end` of a source.
pub struct SrcReader<S: RangeRead> {
    src: S,
    pos: u64,
    end: u64,
    buf: Vec<u8>,
    at: usize,
}

impl<S: RangeRead> SrcReader<S> {
    pub fn new(src: S, pos: u64, end: u64) -> Self {
        SrcReader {
            src,
            pos,
            end,
            buf: Vec::new(),
            at: 0,
        }
    }
}

impl<S: RangeRead> Read for SrcReader<S> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.buf.len() {
            if self.pos >= self.end {
                return Ok(0);
            }
            let want = (self.end - self.pos).min(u64::from(CHUNK)) as u32;
            self.buf = self.src.read_at(self.pos, want)?;
            self.at = 0;
            if self.buf.is_empty() {
                return Ok(0);
            }
            self.pos += self.buf.len() as u64;
        }
        let n = (self.buf.len() - self.at).min(out.len());
        out[..n].copy_from_slice(&self.buf[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// Exactly `len` bytes at `offset`, or [`ZipError::Truncated`].
pub(crate) fn read_exact<S: RangeRead>(src: &S, offset: u64, len: u32) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(len as usize);
    while out.len() < len as usize {
        let chunk = src.read_at(offset + out.len() as u64, len - out.len() as u32)?;
        if chunk.is_empty() {
            return Err(ZipError::Truncated(format!(
                "{len} bytes at offset {offset} are past the end"
            )));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}
