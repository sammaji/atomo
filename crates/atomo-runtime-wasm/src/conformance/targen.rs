//! A small ustar writer for the container kit's `tar` format: the same
//! cases as ZIP (hostile names included, any name bytes), without
//! compression.

/// Fixed modification time of every entry (deterministic archives).
pub const MTIME: u64 = 1_700_000_000;

#[derive(Default)]
pub struct TarBuilder {
    out: Vec<u8>,
}

impl TarBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn file(&mut self, name: impl AsRef<[u8]>, data: &[u8]) -> &mut Self {
        self.out
            .extend_from_slice(&header(name.as_ref(), data.len() as u64, b'0'));
        self.out.extend_from_slice(data);
        let pad = (512 - data.len() % 512) % 512;
        self.out.extend(std::iter::repeat_n(0u8, pad));
        self
    }

    pub fn dir(&mut self, name: impl AsRef<[u8]>) -> &mut Self {
        self.out.extend_from_slice(&header(name.as_ref(), 0, b'5'));
        self
    }

    /// The archive with its end-of-archive marker (two zero blocks).
    pub fn finish(mut self) -> Vec<u8> {
        self.out.extend(std::iter::repeat_n(0u8, 1024));
        self.out
    }
}

/// `value` as `width - 1` octal digits and a NUL.
fn octal(field: &mut [u8], value: u64) {
    let digits = format!("{value:0w$o}", w = field.len() - 1);
    let digits = digits.as_bytes();
    let n = field.len() - 1;
    let start = digits.len().saturating_sub(n);
    field[..n].copy_from_slice(&digits[start..]);
    field[n] = 0;
}

/// A ustar header. Names longer than 100 bytes are split at a `/` into
/// `prefix` and `name` where possible, else truncated (hostile names are
/// written byte for byte).
pub fn header(name: &[u8], size: u64, typeflag: u8) -> [u8; 512] {
    let mut h = [0u8; 512];
    let (prefix, base) = if name.len() <= 100 {
        (&name[..0], name)
    } else {
        match name[..name.len().min(156)]
            .iter()
            .rposition(|&b| b == b'/')
            .filter(|&i| name.len() - i - 1 <= 100)
        {
            Some(i) => (&name[..i], &name[i + 1..]),
            None => (&name[..0], &name[..100]),
        }
    };
    h[..base.len()].copy_from_slice(base);
    octal(
        &mut h[100..108],
        if typeflag == b'5' { 0o755 } else { 0o644 },
    );
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], size);
    octal(&mut h[136..148], MTIME);
    h[156] = typeflag;
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[345..345 + prefix.len()].copy_from_slice(prefix);
    // The checksum is computed with its own field as spaces.
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
    octal(&mut h[148..155], u64::from(sum));
    h[155] = b' ';
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_are_ustar_with_valid_checksums() {
        let mut t = TarBuilder::new();
        t.dir("docs/").file("docs/a.txt", b"hello");
        let out = t.finish();
        assert_eq!(out.len(), 512 * 3 + 1024);
        let h = &out[512..1024];
        assert_eq!(&h[..10], b"docs/a.txt");
        assert_eq!(&h[257..262], b"ustar");
        assert_eq!(&h[124..135], b"00000000005");
        let stored = u32::from_str_radix(std::str::from_utf8(&h[148..154]).unwrap(), 8).unwrap();
        let mut copy = h.to_vec();
        copy[148..156].copy_from_slice(b"        ");
        assert_eq!(stored, copy.iter().map(|&b| u32::from(b)).sum::<u32>());
        assert_eq!(&out[1024..1029], b"hello");
    }

    #[test]
    fn long_names_use_the_prefix_field() {
        let name = format!("{}/{}", "d".repeat(120), "f.txt");
        let h = header(name.as_bytes(), 0, b'0');
        assert_eq!(&h[..5], b"f.txt");
        assert_eq!(&h[345..465], "d".repeat(120).as_bytes());
    }
}
