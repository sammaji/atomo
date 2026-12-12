//! The `atomo-plugin` URI-scheme protocol: one origin per plugin, serving the
//! frontend sandbox's bootstrap and the plugin's own read-only frontend assets,
//! with a CSP on every response (Tauri adds none to custom protocols).
//! Tauri-free so it can be unit tested; `protocols.rs` only adapts requests.
//!
//! URL forms (the host part names the plugin, so every plugin gets its own origin):
//!
//! - macOS/Linux: `atomo-plugin://<label>/<path>`
//! - Windows (WebView2): `http://atomo-plugin.<label>.localhost/<path>`
//!
//! `<label>` is the plugin ID as one DNS label: `-` → `-1`, `.` → `-0`
//! (`acme.hash-tools` → `acme-0hash-1tools`). Plugin IDs may contain both
//! characters, so a plain substitution would be ambiguous; this one is
//! reversible, never produces `--` (IDNA's `xn--`), and keeps the plugin a
//! single label so no plugin's host is a parent domain of another's.
//!
//! Paths:
//! - `__sandbox`: the sandbox document. No plugin code: a script tag for
//!   `__sandbox.js`, under `default-src 'none'`.
//! - `__sandbox.js`: the frame bootstrap (receives a `MessagePort`, starts the
//!   plugin's dedicated worker from a `blob:` URL with the code the host hands
//!   it, pipes ports). The worker loader is embedded in it.
//! - `__worker.js`: the worker loader alone, for the shell's fallback path
//!   (a shell-created worker with tamed globals).
//! - `frontend/…`: the plugin's own files (its single-file ESM bundle, assets),
//!   read-only, confined to `<package>/frontend/` after resolving symlinks.
//!
//! The host `sandbox` (not a plugin label: IDs have two segments, so labels
//! contain `-0`) serves only the bootstrap: the shell's warm spare frame,
//! created before it knows which plugin will use it. A sandboxed
//! frame's origin is opaque whatever its URL, so this costs no isolation.

use std::path::{Path, PathBuf};

use atomo_kernel::atomo_manifest::is_valid_plugin_id;
use atomo_preview::Served;

pub const SCHEME: &str = "atomo-plugin";
/// Host of the plugin-agnostic warm spare frame.
pub const SPARE_LABEL: &str = "sandbox";

/// The worker loader (`packages/shell/src/sandbox/worker-loader.js`).
pub const WORKER_LOADER: &str =
    include_str!("../../../packages/shell/src/sandbox/worker-loader.js");
/// The frame bootstrap (`packages/shell/src/sandbox/frame-bootstrap.js`).
const FRAME_BOOTSTRAP: &str =
    include_str!("../../../packages/shell/src/sandbox/frame-bootstrap.js");

/// Largest file served from a plugin package (the bundle is fully buffered by Tauri).
pub const MAX_ASSET_BYTES: u64 = 16 * 1024 * 1024;

/// Origins of the shell document (bundled, dev server) allowed to read
/// `frontend/*` and `__worker.js` cross-origin: the shell fetches the bundle
/// and hands it to the sandbox. Sandbox frames have an
/// opaque origin (`null`) and never get CORS access.
const SHELL_ORIGINS: &[&str] = &[
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
    "http://localhost:1420",
];

/// Plugin ID → host label (see the module docs). `None` if the ID is invalid
/// or the label would exceed 63 bytes.
pub fn encode_label(id: &str) -> Option<String> {
    if !is_valid_plugin_id(id) {
        return None;
    }
    let mut out = String::with_capacity(id.len() + 8);
    for c in id.chars() {
        match c {
            '-' => out.push_str("-1"),
            '.' => out.push_str("-0"),
            c => out.push(c),
        }
    }
    (out.len() <= 63).then_some(out)
}

/// Host label → plugin ID; rejects anything `encode_label` would not produce.
pub fn decode_label(label: &str) -> Option<String> {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars();
    while let Some(c) = chars.next() {
        match c {
            '-' => match chars.next()? {
                '0' => out.push('.'),
                '1' => out.push('-'),
                _ => return None,
            },
            'a'..='z' | '0'..='9' => out.push(c),
            _ => return None,
        }
    }
    (is_valid_plugin_id(&out) && encode_label(&out).as_deref() == Some(label)).then_some(out)
}

/// Both URL forms of a plugin's origin.
pub fn origins(label: &str) -> [String; 3] {
    [
        format!("{SCHEME}://{label}"),
        format!("http://{SCHEME}.{label}.localhost"),
        format!("https://{SCHEME}.{label}.localhost"),
    ]
}

/// A parsed request: which plugin (`None`: the spare host), which path (still percent-encoded).
#[derive(Debug, PartialEq, Eq)]
pub struct Target {
    pub plugin: Option<String>,
    pub label: String,
    pub path: String,
}

/// Accepts `atomo-plugin://<label>/<path>`, the Windows form
/// `http(s)://atomo-plugin.<label>.localhost/<path>`, and the form wry hands
/// handlers after rewriting it (`atomo-plugin://<label>.localhost/<path>`).
pub fn parse_url(uri: &str) -> Option<Target> {
    let url = url::Url::parse(uri).ok()?;
    let host = url.host_str()?;
    let label = match url.scheme() {
        SCHEME => host.strip_suffix(".localhost").unwrap_or(host),
        "http" | "https" => host
            .strip_prefix(&format!("{SCHEME}."))?
            .strip_suffix(".localhost")?,
        _ => return None,
    };
    if url.port().is_some() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let plugin = if label == SPARE_LABEL {
        None
    } else {
        Some(decode_label(label)?)
    };
    Some(Target {
        plugin,
        label: label.to_owned(),
        path: url.path().trim_start_matches('/').to_owned(),
    })
}

/// What a path names.
#[derive(Debug, PartialEq, Eq)]
pub enum Resource {
    SandboxDocument,
    SandboxScript,
    WorkerLoader,
    /// Relative to the package dir; always starts with `frontend/`.
    Asset(PathBuf),
}

/// Lexical validation: only `frontend/<segments>` with plain names. No
/// `..`, no dot-files, no encoded separators; symlinks are checked later
/// against the canonical package dir.
pub fn resolve_path(path: &str) -> Option<Resource> {
    match path {
        "__sandbox" => return Some(Resource::SandboxDocument),
        "__sandbox.js" => return Some(Resource::SandboxScript),
        "__worker.js" => return Some(Resource::WorkerLoader),
        _ => {}
    }
    let mut rel = PathBuf::new();
    let mut segments = path.split('/');
    if segments.next()? != "frontend" {
        return None;
    }
    let mut any = false;
    for raw in segments {
        // Decoded per segment: an encoded `/` or `\` is a character, and not an allowed one.
        let seg = percent_encoding::percent_decode_str(raw)
            .decode_utf8()
            .ok()?;
        let seg = seg.as_ref();
        let ok = !seg.is_empty()
            && !seg.starts_with('.')
            && seg.len() <= 255
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
        if !ok {
            return None;
        }
        rel.push(seg);
        any = true;
    }
    any.then(|| Path::new("frontend").join(rel))
        .map(Resource::Asset)
}

/// CSP of the sandbox document. Workers created from `blob:` inherit it, so
/// it also binds the plugin's worker: no network, no script but the bootstrap
/// (a single-file bundle needs none), no frames, no images, no styles.
pub fn sandbox_csp(label: &str) -> String {
    let scripts = origins(label)
        .map(|o| format!("{o}/__sandbox.js"))
        .join(" ");
    format!(
        "default-src 'none'; script-src {scripts}; worker-src blob:; connect-src 'none'; \
         img-src 'none'; style-src 'none'; font-src 'none'; media-src 'none'; frame-src 'none'; \
         object-src 'none'; base-uri 'none'; form-action 'none'"
    )
}

/// CSP of every other response: assets are data. A document served from the
/// package (if a plugin ships HTML) is itself sandboxed and script-less.
pub const ASSET_CSP: &str =
    "default-src 'none'; img-src 'self'; style-src 'self'; font-src 'self'; sandbox";

/// The sandbox document: no plugin code, only the bootstrap.
pub const SANDBOX_HTML: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>sandbox</title><script src=\"__sandbox.js\"></script></head><body></body></html>";

/// The served bootstrap: the worker loader embedded as a string, then the frame code.
pub fn sandbox_script() -> String {
    let loader = serde_json::to_string(WORKER_LOADER).expect("string serializes");
    format!("var ATOMO_WORKER_LOADER = {loader};\n{FRAME_BOOTSTRAP}")
}

fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "map") => "application/json",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn base_headers(content_type: &str, csp: String, len: usize) -> Vec<(&'static str, String)> {
    vec![
        ("Content-Type", content_type.into()),
        ("Content-Length", len.to_string()),
        ("Content-Security-Policy", csp),
        ("X-Content-Type-Options", "nosniff".into()),
        ("Referrer-Policy", "no-referrer".into()),
        ("Cache-Control", "no-store".into()),
    ]
}

fn cors(headers: &mut Vec<(&'static str, String)>, origin: Option<&str>) {
    headers.push(("Vary", "Origin".into()));
    if let Some(o) = origin.filter(|o| SHELL_ORIGINS.contains(o)) {
        headers.push(("Access-Control-Allow-Origin", o.into()));
    }
}

/// What the kernel knows about the plugin a request names.
pub struct PluginLookup {
    /// Usable (resolved) with `frontend.runtime == "sandbox"`.
    pub sandboxed: bool,
    pub dir: Option<PathBuf>,
}

/// Serve a request. `lookup` is `None` for unknown plugins.
pub fn serve(
    target: &Target,
    lookup: Option<PluginLookup>,
    origin: Option<&str>,
    head: bool,
) -> Served {
    let Some(resource) = resolve_path(&target.path) else {
        return Served::error(404);
    };
    let lookup = match (&target.plugin, lookup) {
        (Some(_), Some(l)) if l.sandboxed => l,
        // The spare host serves the bootstrap only.
        (None, _)
            if matches!(
                resource,
                Resource::SandboxDocument | Resource::SandboxScript
            ) =>
        {
            PluginLookup {
                sandboxed: true,
                dir: None,
            }
        }
        _ => return Served::error(404),
    };
    let (body, mut headers) = match resource {
        Resource::SandboxDocument => {
            let body = SANDBOX_HTML.as_bytes().to_vec();
            let h = base_headers(
                "text/html; charset=utf-8",
                sandbox_csp(&target.label),
                body.len(),
            );
            (body, h)
        }
        Resource::SandboxScript => {
            let body = sandbox_script().into_bytes();
            let h = base_headers(
                "text/javascript; charset=utf-8",
                ASSET_CSP.into(),
                body.len(),
            );
            (body, h)
        }
        Resource::WorkerLoader => {
            let body = WORKER_LOADER.as_bytes().to_vec();
            let mut h = base_headers(
                "text/javascript; charset=utf-8",
                ASSET_CSP.into(),
                body.len(),
            );
            cors(&mut h, origin);
            (body, h)
        }
        Resource::Asset(rel) => {
            let Some(dir) = lookup.dir else {
                return Served::error(404);
            };
            match read_confined(&dir, &rel) {
                Ok(body) => {
                    let mut h = base_headers(content_type(&rel), ASSET_CSP.into(), body.len());
                    cors(&mut h, origin);
                    (body, h)
                }
                Err(status) => return Served::error(status),
            }
        }
    };
    if head {
        headers.retain(|(k, _)| *k != "Content-Length");
        headers.push(("Content-Length", body.len().to_string()));
        return Served {
            status: 200,
            headers,
            body: Vec::new(),
        };
    }
    Served {
        status: 200,
        headers,
        body,
    }
}

/// Read `<dir>/<rel>` only if it resolves (symlinks included) inside `<dir>/frontend`.
pub fn read_confined(dir: &Path, rel: &Path) -> Result<Vec<u8>, u16> {
    let root = dir.join("frontend").canonicalize().map_err(|_| 404u16)?;
    let full = dir.join(rel).canonicalize().map_err(|_| 404u16)?;
    if !full.starts_with(&root) {
        eprintln!(
            "[atomo] refused plugin asset outside its package: {}",
            full.display()
        );
        return Err(403);
    }
    let meta = std::fs::metadata(&full).map_err(|_| 404u16)?;
    if !meta.is_file() {
        return Err(404);
    }
    if meta.len() > MAX_ASSET_BYTES {
        return Err(413);
    }
    std::fs::read(&full).map_err(|_| 500)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_round_trip_and_are_unambiguous() {
        assert_eq!(encode_label("acme.hash").as_deref(), Some("acme-0hash"));
        assert_eq!(
            encode_label("dev.hello-sandbox").as_deref(),
            Some("dev-0hello-1sandbox")
        );
        assert_eq!(encode_label("a--b.c").as_deref(), Some("a-1-1b-0c"));
        assert_eq!(encode_label("a.b.c").as_deref(), Some("a-0b-0c"));
        for id in ["acme.hash", "a--b.c", "a.b-.c", "x1.y-2.z"] {
            let label = encode_label(id).unwrap();
            assert!(!label.contains("--"), "{label}");
            assert_eq!(decode_label(&label).as_deref(), Some(id));
        }
        assert_eq!(encode_label("Acme.Hash"), None);
        assert_eq!(encode_label("nodot"), None);
        assert_eq!(encode_label(&format!("a.{}", "b".repeat(70))), None);
        for bad in [
            "acme.hash",
            "acme-2hash",
            "acme-",
            "ACME-0X",
            "a-0-0b",
            "-0a-0b",
            "a_b-0c",
        ] {
            assert_eq!(decode_label(bad), None, "{bad}");
        }
    }

    #[test]
    fn parses_every_url_form() {
        let t = parse_url("atomo-plugin://acme-0hash/__sandbox").unwrap();
        assert_eq!(
            (t.plugin.as_deref(), t.path.as_str()),
            (Some("acme.hash"), "__sandbox")
        );
        let t = parse_url("http://atomo-plugin.acme-0hash.localhost/frontend/index.js").unwrap();
        assert_eq!(
            (t.plugin.as_deref(), t.path.as_str()),
            (Some("acme.hash"), "frontend/index.js")
        );
        // Cache-busting queries (dev hot reload) are ignored.
        let t = parse_url("atomo-plugin://acme-0hash/frontend/index.js?v=3").unwrap();
        assert_eq!(t.path, "frontend/index.js");
        let t = parse_url("atomo-plugin://acme-0hash.localhost/frontend/a.png").unwrap();
        assert_eq!(t.plugin.as_deref(), Some("acme.hash"));
        let spare = parse_url("atomo-plugin://sandbox/__sandbox").unwrap();
        assert_eq!(spare.plugin, None);
        assert!(parse_url("atomo-plugin://acme.hash/x").is_none());
        assert!(parse_url("http://atomo-fs.localhost/x").is_none());
        assert!(parse_url("http://atomo-plugin.acme-0hash.localhost:8080/x").is_none());
        assert!(parse_url("http://evil.com/atomo-plugin.acme-0hash.localhost").is_none());
    }

    #[test]
    fn paths_are_confined_lexically() {
        assert_eq!(resolve_path("__sandbox"), Some(Resource::SandboxDocument));
        assert_eq!(
            resolve_path("frontend/assets/logo.png"),
            Some(Resource::Asset(PathBuf::from("frontend/assets/logo.png")))
        );
        for bad in [
            "frontend",
            "frontend/",
            "frontend/../atomo-plugin.json",
            "frontend/%2e%2e/x",
            "frontend/a%2Fb",
            "frontend//x",
            "frontend/.hidden",
            "frontend/a\\b",
            "atomo-plugin.json",
            "/etc/passwd",
            "frontend/a b",
        ] {
            assert_eq!(resolve_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn serves_with_csp_and_refuses_escapes() {
        let dir = tempfile::tempdir().unwrap();
        let fe = dir.path().join("frontend");
        std::fs::create_dir_all(fe.join("assets")).unwrap();
        std::fs::write(fe.join("index.js"), "export default 1;").unwrap();
        std::fs::write(dir.path().join("secret.txt"), "nope").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join("secret.txt"), fe.join("assets/link.txt"))
            .unwrap();
        let lookup = || {
            Some(PluginLookup {
                sandboxed: true,
                dir: Some(dir.path().to_path_buf()),
            })
        };
        let target = |path: &str| Target {
            plugin: Some("acme.hash".into()),
            label: "acme-0hash".into(),
            path: path.into(),
        };
        let doc = serve(&target("__sandbox"), lookup(), None, false);
        assert_eq!(doc.status, 200);
        let csp = doc.header("Content-Security-Policy").unwrap();
        assert!(
            csp.contains("default-src 'none'")
                && csp.contains("connect-src 'none'")
                && csp.contains("worker-src blob:")
        );
        assert!(csp.contains("atomo-plugin://acme-0hash/__sandbox.js"));
        assert!(csp.contains("http://atomo-plugin.acme-0hash.localhost/__sandbox.js"));
        assert!(!String::from_utf8_lossy(&doc.body).contains("export"));

        let js = serve(&target("__sandbox.js"), lookup(), None, false);
        assert!(String::from_utf8_lossy(&js.body).starts_with("var ATOMO_WORKER_LOADER = \""));

        let bundle = serve(
            &target("frontend/index.js"),
            lookup(),
            Some("tauri://localhost"),
            false,
        );
        assert_eq!(bundle.status, 200);
        assert_eq!(bundle.body, b"export default 1;");
        assert_eq!(
            bundle.header("Access-Control-Allow-Origin"),
            Some("tauri://localhost")
        );
        let from_sandbox = serve(&target("frontend/index.js"), lookup(), Some("null"), false);
        assert_eq!(from_sandbox.header("Access-Control-Allow-Origin"), None);

        #[cfg(unix)]
        assert_eq!(
            serve(&target("frontend/assets/link.txt"), lookup(), None, false).status,
            403
        );
        assert_eq!(
            serve(&target("frontend/missing.js"), lookup(), None, false).status,
            404
        );
        assert_eq!(
            serve(&target("frontend/index.js"), None, None, false).status,
            404
        );
        let in_realm = Some(PluginLookup {
            sandboxed: false,
            dir: Some(dir.path().to_path_buf()),
        });
        assert_eq!(
            serve(&target("frontend/index.js"), in_realm, None, false).status,
            404
        );
        assert_eq!(
            serve(&target("__origin-probe"), lookup(), None, false).status,
            404,
            "no diagnostic pages"
        );

        let spare = |path: &str| Target {
            plugin: None,
            label: SPARE_LABEL.into(),
            path: path.into(),
        };
        assert_eq!(serve(&spare("__sandbox"), None, None, false).status, 200);
        assert_eq!(serve(&spare("__sandbox.js"), None, None, false).status, 200);
        assert_eq!(
            serve(&spare("frontend/index.js"), None, None, false).status,
            404
        );
        assert_eq!(serve(&spare("__worker.js"), None, None, false).status, 404);
    }
}
