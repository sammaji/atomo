//! HTTP pieces for serving file bytes over custom URL schemes, independent of
//! Tauri: host URLs in each platform's form, request-path parsing, `Range` parsing, and [`Served`]
//! responses the app's protocol handlers copy verbatim.
//!
//! Custom schemes are spelled differently per platform (Tauri/wry):
//!
//! | OS | URL |
//! |---|---|
//! | macOS, Linux | `<scheme>://localhost/<path>` |
//! | Windows (and Android) | `http://<scheme>.localhost/<path>` |
//!
//! [`host_url`] builds the platform's form; [`request_path`] accepts both, so
//! a handler never cares which one the webview used. The SDK's `hostUrl()`
//! mirrors [`host_url_for`].

use url::Url;

/// Largest body of one response. Tauri buffers protocol responses fully, so
/// media elements page through big files with `Range` requests.
pub const MAX_CHUNK: u64 = 1 << 20;

/// Largest body served whole to a request *without* `Range` (an `<img>`, a
/// `fetch()`): such clients don't page, so capping them at [`MAX_CHUNK`]
/// would truncate every photo. Larger files answer with the first chunk as
/// `206` (media elements continue with `Range`).
pub const MAX_WHOLE: u64 = 32 << 20;

/// Whether this platform uses the `http://<scheme>.localhost` form.
pub const fn windows_form() -> bool {
    cfg!(any(target_os = "windows", target_os = "android"))
}

/// `path` (already percent-encoded, no leading `/`) under `scheme`, in this
/// platform's form.
pub fn host_url(scheme: &str, path: &str) -> String {
    host_url_for(scheme, path, windows_form())
}

/// [`host_url`] for an explicit form (`windows: true` → `http://<scheme>.localhost/…`).
pub fn host_url_for(scheme: &str, path: &str, windows: bool) -> String {
    let path = path.trim_start_matches('/');
    if windows {
        format!("http://{scheme}.localhost/{path}")
    } else {
        format!("{scheme}://localhost/{path}")
    }
}

/// The decoded path segments of a request to `scheme`, in either URL form;
/// `None` if the URL is not addressed to `scheme`.
pub fn request_path(scheme: &str, uri: &str) -> Option<Vec<String>> {
    let url = Url::parse(uri).ok()?;
    let host = url.host_str().unwrap_or("");
    let ours = if url.scheme() == scheme {
        host == "localhost" || host.is_empty()
    } else {
        matches!(url.scheme(), "http" | "https") && host.strip_suffix(".localhost") == Some(scheme)
    };
    if !ours {
        return None;
    }
    Some(
        url.path_segments()?
            .filter(|s| !s.is_empty())
            .map(|s| {
                percent_encoding::percent_decode_str(s)
                    .decode_utf8_lossy()
                    .into_owned()
            })
            .collect(),
    )
}

/// Percent-encode one path segment (a file name in a capability URL).
pub fn encode_segment(s: &str) -> String {
    const SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    percent_encoding::utf8_percent_encode(s, SEGMENT).to_string()
}

/// One `Range: bytes=` spec, as requested (not yet resolved against a length).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRange {
    /// `bytes=start-` or `bytes=start-end` (inclusive end).
    From(u64, Option<u64>),
    /// `bytes=-n`: the last `n` bytes.
    Suffix(u64),
}

/// The header is not a single-unit `bytes=` range we understand.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid Range header")]
pub struct InvalidRange;

/// Parse a `Range` header. Only the first range of a multi-range request is
/// honored (media elements never send more than one).
pub fn parse_range(header: &str) -> Result<ByteRange, InvalidRange> {
    let spec = header
        .trim()
        .strip_prefix("bytes=")
        .ok_or(InvalidRange)?
        .split(',')
        .next()
        .ok_or(InvalidRange)?
        .trim();
    let (a, b) = spec.split_once('-').ok_or(InvalidRange)?;
    let num = |s: &str| s.trim().parse::<u64>().map_err(|_| InvalidRange);
    match (a.trim().is_empty(), b.trim().is_empty()) {
        (true, true) => Err(InvalidRange),
        (true, false) => Ok(ByteRange::Suffix(num(b)?)),
        (false, true) => Ok(ByteRange::From(num(a)?, None)),
        (false, false) => {
            let (s, e) = (num(a)?, num(b)?);
            if e < s {
                return Err(InvalidRange);
            }
            Ok(ByteRange::From(s, Some(e)))
        }
    }
}

impl ByteRange {
    /// The inclusive `(start, end)` this range selects in a resource of
    /// `total` bytes, capped at `max` bytes; `None` when unsatisfiable (416).
    pub fn resolve(self, total: u64, max: u64) -> Option<(u64, u64)> {
        let (start, end) = match self {
            ByteRange::From(s, e) => (s, e.unwrap_or(u64::MAX)),
            ByteRange::Suffix(0) => return None,
            ByteRange::Suffix(n) => (total.saturating_sub(n), u64::MAX),
        };
        if start >= total {
            return None;
        }
        let end = end.min(total - 1).min(start + max.max(1) - 1);
        Some((start, end))
    }
}

/// CORS for capability URLs: the shell's realm `fetch`es them (text and
/// Markdown previewers read ranges), and its origin differs from the
/// `atomo-fs` scheme. `*` grants nothing extra: the unguessable token is the
/// capability, and responses carry no credentials.
pub const CORS_HEADERS: &[(&str, &str)] = &[
    ("Access-Control-Allow-Origin", "*"),
    (
        "Access-Control-Expose-Headers",
        "Content-Range, Content-Length, Accept-Ranges",
    ),
];

/// The answer to a CORS preflight (`Range` is not a CORS-safelisted header everywhere).
pub fn preflight() -> Served {
    let mut served = Served::error(204);
    served.headers.extend([
        ("Access-Control-Allow-Methods", "GET, HEAD".to_owned()),
        ("Access-Control-Allow-Headers", "Range".to_owned()),
        ("Access-Control-Max-Age", "600".to_owned()),
    ]);
    served
}

/// A complete protocol response; the app copies status, headers and body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

impl Served {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// A bodyless error (404, 410, 503…).
    pub fn error(status: u16) -> Served {
        Served {
            status,
            headers: vec![
                ("Content-Length", "0".into()),
                ("Cache-Control", "no-store".into()),
            ],
            body: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preflight_allows_range_reads_only() {
        let p = preflight();
        assert_eq!(p.status, 204);
        assert_eq!(p.header("access-control-allow-methods"), Some("GET, HEAD"));
        assert_eq!(p.header("Access-Control-Allow-Headers"), Some("Range"));
        assert!(p.body.is_empty());
    }

    #[test]
    fn host_urls_in_both_forms() {
        assert_eq!(
            host_url_for("atomo-fs", "tok/a%20b.mp4", false),
            "atomo-fs://localhost/tok/a%20b.mp4"
        );
        assert_eq!(
            host_url_for("atomo-fs", "/tok/x", true),
            "http://atomo-fs.localhost/tok/x"
        );
        for windows in [false, true] {
            let u = host_url_for("atomo-thumb", "abc/%C3%A9%20x.png", windows);
            assert_eq!(request_path("atomo-thumb", &u).unwrap(), ["abc", "é x.png"]);
            assert_eq!(request_path("atomo-fs", &u), None);
        }
        assert_eq!(request_path("atomo-fs", "http://evil.com/x"), None);
        assert_eq!(request_path("atomo-fs", "atomo-fs://other/x"), None);
        assert_eq!(encode_segment("a b/c%.txt"), "a%20b%2Fc%25.txt");
    }

    #[test]
    fn range_parsing() {
        use ByteRange::*;
        assert_eq!(parse_range("bytes=0-"), Ok(From(0, None)));
        assert_eq!(parse_range("bytes=10-19"), Ok(From(10, Some(19))));
        assert_eq!(parse_range("bytes=-500"), Ok(Suffix(500)));
        assert_eq!(parse_range("bytes=5-9, 20-30"), Ok(From(5, Some(9))));
        for bad in [
            "bytes=",
            "bytes=-",
            "bytes=9-5",
            "items=0-1",
            "bytes=a-b",
            "0-1",
        ] {
            assert_eq!(parse_range(bad), Err(InvalidRange), "{bad}");
        }
    }

    #[test]
    fn range_resolution() {
        use ByteRange::*;
        assert_eq!(From(0, None).resolve(100, 1000), Some((0, 99)));
        assert_eq!(From(0, None).resolve(5000, 1000), Some((0, 999)));
        assert_eq!(From(10, Some(19)).resolve(100, 1000), Some((10, 19)));
        assert_eq!(From(90, Some(500)).resolve(100, 1000), Some((90, 99)));
        assert_eq!(From(100, None).resolve(100, 1000), None);
        assert_eq!(Suffix(30).resolve(100, 1000), Some((70, 99)));
        // A suffix longer than the file selects all of it.
        assert_eq!(Suffix(500).resolve(100, 1000), Some((0, 99)));
        assert_eq!(Suffix(0).resolve(100, 1000), None);
        assert_eq!(From(0, None).resolve(0, 1000), None);
    }
}
