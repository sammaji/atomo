//! Content sniffing over prefix bytes: magic numbers and shebangs.
//!
//! Pure Rust with no C parsers, since it runs on untrusted file content: the
//! `infer` crate plus a few local rules. It only reads the bytes it is given, never the file, and is
//! used only when the name is unknown or ambiguous. Callers cache results per
//! entry version.

/// How many leading bytes sniffing looks at; callers should read at least this many.
pub const SNIFF_LEN: usize = 4096;

/// The MIME type implied by the content's leading bytes, if recognizable.
pub fn sniff(prefix: &[u8]) -> Option<&'static str> {
    if let Some(m) = shebang(prefix) {
        return Some(m);
    }
    if let Some(t) = infer::get(prefix) {
        return Some(t.mime_type());
    }
    if is_mpeg_ts(prefix) {
        return Some("video/mp2t");
    }
    None
}

/// Binary magic only: no shebangs or other text formats.
pub(crate) fn sniff_binary(prefix: &[u8]) -> Option<&'static str> {
    if prefix.starts_with(b"#!") {
        return None;
    }
    match infer::get(prefix).map(|t| t.mime_type()) {
        Some(m) if !m.starts_with("text/") => Some(m),
        _ => is_mpeg_ts(prefix).then_some("video/mp2t"),
    }
}

/// A script's type from its `#!` line (`#!/usr/bin/env python3` → `text/x-python`).
pub fn shebang(prefix: &[u8]) -> Option<&'static str> {
    let rest = prefix.strip_prefix(b"#!")?;
    let line = rest.split(|&b| b == b'\n').next()?;
    let line = std::str::from_utf8(line).ok()?.trim();
    let mut words = line.split_whitespace();
    let mut prog = words.next()?.rsplit('/').next()?;
    if prog == "env" {
        // Skip `env` options such as `-S`.
        prog = words.find(|w| !w.starts_with('-'))?;
    }
    let prog = prog.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    Some(match prog {
        "sh" | "bash" | "zsh" | "ksh" | "dash" | "ash" | "fish" | "csh" | "tcsh" => {
            "application/x-shellscript"
        }
        "python" | "pypy" => "text/x-python",
        "node" | "deno" | "bun" => "text/javascript",
        "ruby" => "text/x-ruby",
        "perl" => "text/x-perl",
        "php" => "application/x-php",
        "lua" | "luajit" => "text/x-lua",
        "pwsh" => "text/x-powershell",
        "Rscript" => "text/x-r",
        _ => "text/plain",
    })
}

/// MPEG transport stream: sync byte 0x47 every 188 bytes.
fn is_mpeg_ts(p: &[u8]) -> bool {
    p.len() >= 188 * 3 && [0, 188, 376].iter().all(|&i| p[i] == 0x47)
}

/// Heuristic: valid UTF-8 (a truncated final character is fine) with no NUL or
/// most other C0 control bytes.
pub fn looks_like_text(prefix: &[u8]) -> bool {
    if prefix.is_empty() {
        return false;
    }
    let valid = match std::str::from_utf8(prefix) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none() && e.valid_up_to() + 4 > prefix.len(),
    };
    valid
        && !prefix
            .iter()
            .any(|&b| b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t' | 0x0c | 0x1b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic() {
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"), Some("image/png"));
        assert_eq!(sniff(b"%PDF-1.7\n"), Some("application/pdf"));
        assert_eq!(sniff(b"PK\x03\x04\x14\0\0\0"), Some("application/zip"));
        assert_eq!(sniff(b"hello"), None);
        let mut ts = vec![0u8; 600];
        ts[0] = 0x47;
        ts[188] = 0x47;
        ts[376] = 0x47;
        assert_eq!(sniff(&ts), Some("video/mp2t"));
    }

    #[test]
    fn shebangs() {
        assert_eq!(
            shebang(b"#!/bin/bash\necho"),
            Some("application/x-shellscript")
        );
        assert_eq!(shebang(b"#!/usr/bin/env python3\n"), Some("text/x-python"));
        assert_eq!(
            shebang(b"#!/usr/bin/env -S node --x\n"),
            Some("text/javascript")
        );
        assert_eq!(shebang(b"#!/usr/bin/python3.12"), Some("text/x-python"));
        assert_eq!(shebang(b"no"), None);
    }

    #[test]
    fn text_heuristic() {
        assert!(looks_like_text(b"fn main() {}\n"));
        assert!(looks_like_text("caf\u{e9}".as_bytes()));
        assert!(looks_like_text(&"caf\u{e9}".as_bytes()[..4])); // truncated
        assert!(!looks_like_text(b"\x00\x01\x02"));
        assert!(!looks_like_text(b"\xff\xfe\xfd\xfc\xfb"));
    }
}
