//! URIs: canonicalization, navigation helpers and name validation.
//!
//! # Canonical form
//!
//! Every URI that enters the router is canonicalized; grant checks, cache keys,
//! watch registrations and change events all use the result.
//!
//! - **Parsing** is WHATWG (`url` crate): scheme and special-scheme hosts are
//!   lowercased, `file://localhost/` becomes `file:///`, default ports drop.
//! - **Path segments** are percent-decoded and re-encoded with one fixed set:
//!   unreserved characters and `$&'()*+,;=:@` stay literal; everything else,
//!   including `!` (so the container separator `!/` is unambiguous) and all
//!   non-ASCII bytes, is `%XX` with uppercase hex. `%7e` and `~` canonicalize
//!   to `~`; `é` to `%C3%A9`.
//! - **`.` and `..`** (also percent-encoded) are resolved and clamp at the
//!   root, so `..` can never escape it. Empty segments (`a//b`) collapse.
//! - **Trailing slashes** are dropped: a directory is `file:///Users/me`, not
//!   `file:///Users/me/`. Roots keep their slash (`file:///`, `file:///C:/`,
//!   `zip:file:///a.zip!/`).
//! - **Fragments** are dropped; queries are kept (virtual providers use them).
//! - **Unicode normalization is not applied to the URI**: bytes are preserved,
//!   because byte-exact file systems (ext4) treat NFC and NFD names as two
//!   files. Equality and cache keys use [`key`] instead, which is NFC and, for
//!   case-insensitive volumes, case-folded. On macOS (APFS: normalization-
//!   insensitive, HFS+ stores NFD) `café` typed in NFC and listed in NFD get
//!   the same key.
//!
//! # Layered (container) URIs
//!
//! `zip:file:///a.zip!/docs/readme.md` is the container scheme, the outer URI,
//! `!/`, and the inner path. Parsing splits on the *last* `!/`, so
//! nesting is composition: `tar:zip:file:///x.zip!/y.tar!/z.txt`. See
//! [`split_container`] and [`container_uri`].

use std::borrow::Cow;

use icu_normalizer::ComposingNormalizerBorrowed;
use percent_encoding::{percent_decode_str, percent_encode, AsciiSet, NON_ALPHANUMERIC};
use url::Url;

use crate::{VfsError, VfsResult};

mod names;

pub use names::{check_name, is_valid_name, validate_name, NameError, NameRules};

/// Characters percent-encoded in canonical path segments.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~')
    .remove(b'$')
    .remove(b'&')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')')
    .remove(b'*')
    .remove(b'+')
    .remove(b',')
    .remove(b';')
    .remove(b'=')
    .remove(b':')
    .remove(b'@');

const CONTAINER_SEP: &str = "!/";

/// Parse and canonicalize (see the module docs).
pub fn canonicalize(uri: &str) -> VfsResult<Url> {
    let url = Url::parse(uri).map_err(|e| VfsError::InvalidUri(format!("{uri}: {e}")))?;
    canonicalize_url(url)
}

/// Canonicalize an already parsed URL.
pub fn canonicalize_url(mut url: Url) -> VfsResult<Url> {
    url.set_fragment(None);
    if let Some(c) = split_container(&url) {
        let outer = canonicalize(c.outer)?;
        let inner = normalize_segments(c.inner.split('/'), false);
        return build_container(c.scheme, &outer, &inner, url.query());
    }
    if url.cannot_be_a_base() {
        // Opaque URIs (`synthetic:?count=5`, `search:?q=…`) are identities as written.
        return Ok(url);
    }
    if !url.has_host() && url.scheme() != "file" {
        // `mem:/a` and `mem:///a` are the same resource.
        let _ = url.set_host(Some(""));
    }
    let is_file = url.scheme() == "file";
    let segs = normalize_segments(url.path_segments().into_iter().flatten(), is_file);
    url.set_path(&hier_path(&segs, is_file));
    Ok(url)
}

/// Resolve dot segments (clamped at the root), drop empty segments and
/// re-encode each one canonically.
fn normalize_segments<'a>(raw: impl Iterator<Item = &'a str>, is_file: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for seg in raw {
        let bytes: Cow<'_, [u8]> = percent_decode_str(seg).into();
        match &*bytes {
            b"" | b"." => {}
            b".." => {
                // A Windows drive letter is part of the root, not a directory.
                if !(is_file && out.len() == 1 && is_drive(&out[0])) {
                    out.pop();
                }
            }
            b => out.push(percent_encode(b, SEGMENT).to_string()),
        }
    }
    out
}

fn is_drive(seg: &str) -> bool {
    let b = seg.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn hier_path(segs: &[String], is_file: bool) -> String {
    let mut path = String::with_capacity(segs.iter().map(|s| s.len() + 1).sum::<usize>() + 1);
    for s in segs {
        path.push('/');
        path.push_str(s);
    }
    if path.is_empty() || (is_file && segs.len() == 1 && is_drive(&segs[0])) {
        path.push('/');
    }
    path
}

fn build_container(
    scheme: &str,
    outer: &Url,
    inner: &[String],
    query: Option<&str>,
) -> VfsResult<Url> {
    let mut s = format!("{scheme}:{}!", outer.as_str());
    if inner.is_empty() {
        s.push('/');
    }
    for seg in inner {
        s.push('/');
        s.push_str(seg);
    }
    if let Some(q) = query {
        s.push('?');
        s.push_str(q);
    }
    Url::parse(&s).map_err(|e| VfsError::InvalidUri(format!("{s}: {e}")))
}

/// The parts of a layered URI. `inner` always starts with `/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerUri<'a> {
    pub scheme: &'a str,
    pub outer: &'a str,
    pub inner: &'a str,
}

/// Split `zip:file:///a.zip!/dir` into `zip`, `file:///a.zip` and `/dir`, on
/// the *last* `!/`. `None` for non-container URIs.
pub fn split_container(url: &Url) -> Option<ContainerUri<'_>> {
    if !url.cannot_be_a_base() {
        return None;
    }
    let path = url.path();
    let at = path.rfind(CONTAINER_SEP)?;
    let outer = &path[..at];
    // The outer part must itself be a URI (`scheme:` prefix).
    let colon = outer.find(':')?;
    if colon == 0
        || !outer[..colon]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    {
        return None;
    }
    Some(ContainerUri {
        scheme: url.scheme(),
        outer,
        inner: &path[at + 1..],
    })
}

/// Build `scheme:outer!/inner` canonically (`inner` is `/`-separated, decoded
/// or encoded; it is normalized and clamped like any path).
pub fn container_uri(scheme: &str, outer: &Url, inner: &str) -> VfsResult<Url> {
    let outer = canonicalize(outer.as_str())?;
    build_container(
        scheme,
        &outer,
        &normalize_segments(inner.split('/'), false),
        None,
    )
}

/// The containing directory; `None` at a root and for opaque URIs. The parent
/// of a container's root is the directory holding the container file.
pub fn parent(url: &Url) -> Option<Url> {
    if let Some(c) = split_container(url) {
        let outer = Url::parse(c.outer).ok()?;
        let mut segs = normalize_segments(c.inner.split('/'), false);
        if segs.pop().is_none() {
            return parent(&outer);
        }
        return build_container(c.scheme, &outer, &segs, None).ok();
    }
    if url.cannot_be_a_base() {
        return None;
    }
    let is_file = url.scheme() == "file";
    let mut segs = normalize_segments(url.path_segments()?, is_file);
    if segs.is_empty() || (is_file && segs.len() == 1 && is_drive(&segs[0])) {
        return None;
    }
    segs.pop();
    let mut out = url.clone();
    out.set_query(None);
    out.set_fragment(None);
    out.set_path(&hier_path(&segs, is_file));
    Some(out)
}

/// `parent` + `/` + `name`, after validating `name` with the host's rules.
pub fn join(parent: &Url, name: &str) -> VfsResult<Url> {
    validate_name(name)?;
    let enc = percent_encode(name.as_bytes(), SEGMENT).to_string();
    if let Some(c) = split_container(parent) {
        let outer = Url::parse(c.outer).map_err(|e| VfsError::InvalidUri(e.to_string()))?;
        let mut segs = normalize_segments(c.inner.split('/'), false);
        segs.push(enc);
        return build_container(c.scheme, &outer, &segs, None);
    }
    if parent.cannot_be_a_base() {
        return Err(VfsError::InvalidUri(format!("{parent} has no children")));
    }
    let is_file = parent.scheme() == "file";
    let mut segs = normalize_segments(parent.path_segments().into_iter().flatten(), is_file);
    segs.push(enc);
    let mut out = parent.clone();
    out.set_query(None);
    out.set_fragment(None);
    out.set_path(&hier_path(&segs, is_file));
    Ok(out)
}

/// The decoded last segment; `None` at a root. A container root is named
/// after its container file.
pub fn file_name(url: &Url) -> Option<String> {
    if let Some(c) = split_container(url) {
        return match c.inner.trim_end_matches('/').rsplit_once('/') {
            Some((_, last)) if !last.is_empty() => Some(decode(last)),
            _ => file_name(&Url::parse(c.outer).ok()?),
        };
    }
    if url.cannot_be_a_base() {
        return None;
    }
    let last = url.path_segments()?.rev().find(|s| !s.is_empty())?;
    if url.scheme() == "file"
        && is_drive(last)
        && url.path_segments()?.filter(|s| !s.is_empty()).count() == 1
    {
        return None;
    }
    Some(decode(last))
}

fn decode(seg: &str) -> String {
    percent_decode_str(seg).decode_utf8_lossy().into_owned()
}

/// One breadcrumb: a display label and the URI it navigates to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub label: String,
    pub uri: Url,
}

/// Breadcrumbs from the root to `url` inclusive. The root is labelled with the
/// host (`sftp://me@host/…` → `host`), the drive (`C:`) or `/`; a container
/// file's crumb points at the container's root, so clicking it browses inside.
pub fn segments(url: &Url) -> Vec<Segment> {
    if let Some(c) = split_container(url) {
        let Ok(outer) = Url::parse(c.outer) else {
            return vec![];
        };
        let mut out = segments(&outer);
        if let Some(last) = out.last_mut() {
            if let Ok(root) = build_container(c.scheme, &outer, &[], None) {
                last.uri = root;
            }
        }
        let mut acc = Vec::new();
        for seg in normalize_segments(c.inner.split('/'), false) {
            let label = decode(&seg);
            acc.push(seg);
            if let Ok(uri) = build_container(c.scheme, &outer, &acc, None) {
                out.push(Segment { label, uri });
            }
        }
        return out;
    }
    if url.cannot_be_a_base() {
        return vec![Segment {
            label: url.as_str().to_owned(),
            uri: url.clone(),
        }];
    }
    let is_file = url.scheme() == "file";
    let segs = normalize_segments(url.path_segments().into_iter().flatten(), is_file);
    let mut base = url.clone();
    base.set_query(None);
    base.set_fragment(None);
    let at = |n: usize| {
        let mut u = base.clone();
        u.set_path(&hier_path(&segs[..n], is_file));
        u
    };
    let host = url.host_str().unwrap_or("");
    let drive = is_file && segs.first().is_some_and(|s| is_drive(s));
    let mut out = vec![Segment {
        label: if !host.is_empty() {
            host.to_owned()
        } else if drive {
            segs[0].clone()
        } else {
            "/".to_owned()
        },
        uri: at(usize::from(drive)),
    }];
    for n in (usize::from(drive) + 1)..=segs.len() {
        out.push(Segment {
            label: decode(&segs[n - 1]),
            uri: at(n),
        });
    }
    out
}

/// The equality / cache key of a canonical URI: percent-decoded, NFC, and
/// case-folded when the volume is case-insensitive. Two URIs with equal keys
/// name the same resource. Not a URI; never parse it.
pub fn key(url: &Url, case_insensitive: bool) -> String {
    let decoded = percent_decode_str(url.as_str()).decode_utf8_lossy();
    let nfc = ComposingNormalizerBorrowed::new_nfc().normalize(&decoded);
    if case_insensitive {
        nfc.to_lowercase()
    } else {
        nfc.into_owned()
    }
}

#[cfg(test)]
mod tests;
