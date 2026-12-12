//! The URIs a provider is handed: canonical, of its own scheme, with
//! percent-encoded path segments (`gdrive:///My%20Drive/notes.md`).

/// Why a URI could not be taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UriError(pub String);

impl std::fmt::Display for UriError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UriError {}

/// The decoded path segments: `gdrive:///a/b%20c` → `["a", "b c"]`; the root
/// has none. The authority (`scheme://authority/…`), query and fragment are
/// ignored.
pub fn path_segments(uri: &str) -> Result<Vec<String>, UriError> {
    let (_, rest) = uri
        .split_once(':')
        .ok_or_else(|| UriError(format!("`{uri}` has no scheme")))?;
    let path = match rest.strip_prefix("//") {
        Some(after) => after.find('/').map_or("", |i| &after[i..]),
        None => rest,
    };
    let path = path.split(['?', '#']).next().unwrap_or("");
    path.split('/')
        .filter(|s| !s.is_empty())
        .map(decode)
        .collect()
}

/// The last decoded segment (`""` for the root).
pub fn file_name(uri: &str) -> Result<String, UriError> {
    Ok(path_segments(uri)?.pop().unwrap_or_default())
}

/// Percent-decode one segment as UTF-8.
pub fn decode(segment: &str) -> Result<String, UriError> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or_else(|| UriError(format!("bad escape in `{segment}`")))?;
            out.push(hex);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| UriError(format!("`{segment}` is not UTF-8")))
}

/// Percent-encode a name for use as one path segment.
pub fn encode(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments() {
        assert_eq!(path_segments("mem:///").unwrap(), Vec::<String>::new());
        assert_eq!(
            path_segments("gdrive:///My%20Drive/caf%C3%A9.txt").unwrap(),
            ["My Drive", "café.txt"]
        );
        assert_eq!(path_segments("s3://bucket/a/b?x#y").unwrap(), ["a", "b"]);
        assert_eq!(file_name("x:///a/b%2Fc").unwrap(), "b/c");
        assert!(path_segments("x:///a%2").is_err());
        assert!(path_segments("x:///%FF").is_err());
        assert_eq!(encode("a b/ç"), "a%20b%2F%C3%A7");
        assert_eq!(decode(&encode("100% #1 ?&=+")).unwrap(), "100% #1 ?&=+");
    }
}
