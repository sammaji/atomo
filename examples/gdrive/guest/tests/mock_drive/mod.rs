//! A local stand-in for the Drive v3 API over plain HTTP: enough of
//! `files.list` (two items per page, so every listing pages), `drives.list`,
//! `files.get` (metadata, `alt=media` with ranges) and `files.export`.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

use atomo_vfs::Url;
use parking_lot::Mutex;
use serde_json::{json, Value};

pub const TOKEN: &str = "tok-1";
pub const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
const FOLDER: &str = "application/vnd.google-apps.folder";
const PAGE: usize = 2;

pub struct MockFile {
    pub id: &'static str,
    pub name: &'static str,
    pub mime: &'static str,
    pub parent: &'static str,
    pub created: &'static str,
    pub content: Vec<u8>,
    pub drive: Option<&'static str>,
    pub shared_with_me: bool,
}

fn item(
    id: &'static str,
    name: &'static str,
    mime: &'static str,
    parent: &'static str,
) -> MockFile {
    MockFile {
        id,
        name,
        mime,
        parent,
        created: "2024-01-01T00:00:00.000Z",
        content: Vec::new(),
        drive: None,
        shared_with_me: false,
    }
}

pub fn big() -> Vec<u8> {
    (0..3000u32).map(|i| (i % 251) as u8).collect()
}

/// My Drive: two `hello.txt`, `Notes/deep.md`, a Google Doc, a form (not
/// downloadable), a name with a slash, a large file and a rate-limited one.
/// Shared with me: one PDF. Shared drive `Team`: `team.txt`.
pub fn files() -> Vec<MockFile> {
    vec![
        MockFile {
            content: b"hello world".to_vec(),
            ..item("H1", "hello.txt", "text/plain", "root")
        },
        MockFile {
            content: b"second".to_vec(),
            created: "2024-06-01T00:00:00.000Z",
            ..item("H2zzzzzz", "hello.txt", "text/plain", "root")
        },
        item("N1", "Notes", FOLDER, "root"),
        MockFile {
            content: b"# deep".to_vec(),
            ..item("D1", "deep.md", "text/markdown", "N1")
        },
        MockFile {
            content: b"PK fake docx".to_vec(),
            ..item("G1", "Plan", "application/vnd.google-apps.document", "root")
        },
        item("F1", "Survey", "application/vnd.google-apps.form", "root"),
        MockFile {
            content: b"slash".to_vec(),
            ..item("S1", "a/b.txt", "text/plain", "root")
        },
        MockFile {
            content: big(),
            ..item("B1", "big.bin", "application/octet-stream", "root")
        },
        MockFile {
            content: b"never".to_vec(),
            ..item("R1", "busy.txt", "text/plain", "root")
        },
        MockFile {
            content: b"%PDF".to_vec(),
            shared_with_me: true,
            ..item("A1", "From Ann.pdf", "application/pdf", "elsewhere")
        },
        MockFile {
            content: b"team".to_vec(),
            drive: Some("0AT"),
            ..item("T1", "team.txt", "text/plain", "0AT")
        },
    ]
}

fn resource(f: &MockFile) -> Value {
    let mut v = json!({
        "id": f.id, "name": f.name, "mimeType": f.mime,
        "createdTime": f.created, "modifiedTime": "2024-07-01T10:00:00.000Z", "version": "4",
    });
    if !f.mime.starts_with("application/vnd.google-apps.") {
        v["size"] = json!(f.content.len().to_string());
        v["md5Checksum"] = json!(format!("md5-{}", f.id));
    }
    if let Some(d) = f.drive {
        v["driveId"] = json!(d);
    }
    v
}

/// What the API saw: `(path and query, authorization header)`.
pub type Seen = Arc<Mutex<Vec<(String, Option<String>)>>>;

/// Serve the mock on a loopback port; returns its base URL.
pub fn serve() -> (String, Seen) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let seen: Seen = Default::default();
    let log = seen.clone();
    let files = Arc::new(files());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (log, files) = (log.clone(), files.clone());
            std::thread::spawn(move || handle(stream, &files, &log));
        }
    });
    (base, seen)
}

fn handle(stream: TcpStream, files: &[MockFile], seen: &Seen) {
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    let _ = reader.read_line(&mut line);
    let target = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).is_err() || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    let auth = headers.get("authorization").cloned();
    seen.lock().push((target.clone(), auth.clone()));
    let (status, body) = if auth.as_deref() != Some(&format!("Bearer {TOKEN}")) {
        error(401, "authError")
    } else {
        route(&target, &headers, files)
    };
    let mut out = &stream;
    let _ = write!(
        out,
        "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let _ = out.write_all(&body);
}

fn error(status: u16, reason: &str) -> (u16, Vec<u8>) {
    let body =
        json!({ "error": { "code": status, "message": reason, "errors": [{ "reason": reason }] } });
    (status, body.to_string().into_bytes())
}

fn ok(body: Value) -> (u16, Vec<u8>) {
    (200, body.to_string().into_bytes())
}

fn route(target: &str, headers: &HashMap<String, String>, files: &[MockFile]) -> (u16, Vec<u8>) {
    let url = Url::parse(&format!("http://mock{target}")).unwrap();
    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let segments: Vec<&str> = url.path_segments().map(|s| s.collect()).unwrap_or_default();
    match segments.as_slice() {
        ["drive", "v3", "files"] => list(&q, files),
        ["drive", "v3", "drives"] => ok(json!({
            "drives": [{ "id": "0AT", "name": "Team", "createdTime": "2020-01-01T00:00:00Z" }]
        })),
        ["drive", "v3", "files", id] => {
            let Some(f) = files.iter().find(|f| f.id == *id) else {
                return error(404, "notFound");
            };
            if q.get("alt").map(String::as_str) != Some("media") {
                return ok(resource(f));
            }
            if f.id == "R1" {
                return error(403, "userRateLimitExceeded");
            }
            ranged(&f.content, headers.get("range"))
        }
        ["drive", "v3", "files", id, "export"] => match files.iter().find(|f| f.id == *id) {
            Some(f) if q.get("mimeType").map(String::as_str) == Some(DOCX) => {
                (200, f.content.clone())
            }
            Some(_) => error(400, "badRequest"),
            None => error(404, "notFound"),
        },
        _ => error(404, "notFound"),
    }
}

fn list(q: &HashMap<String, String>, files: &[MockFile]) -> (u16, Vec<u8>) {
    let query = q.get("q").cloned().unwrap_or_default();
    let matching: Vec<&MockFile> = if query == "sharedWithMe = true and trashed = false" {
        files.iter().filter(|f| f.shared_with_me).collect()
    } else if let Some(parent) = query
        .strip_prefix('\'')
        .and_then(|r| r.strip_suffix("' in parents and trashed = false"))
    {
        let in_drive = files.iter().any(|f| f.drive == Some(parent));
        let scoped = q.get("corpora").map(String::as_str) == Some("drive")
            && q.get("driveId").map(String::as_str) == Some(parent);
        if in_drive && !scoped {
            return error(400, "teamDriveIdRequired");
        }
        files.iter().filter(|f| f.parent == parent).collect()
    } else {
        return error(400, "invalidQuery");
    };
    let start: usize = q.get("pageToken").and_then(|t| t.parse().ok()).unwrap_or(0);
    let page: Vec<Value> = matching
        .iter()
        .skip(start)
        .take(PAGE)
        .map(|f| resource(f))
        .collect();
    let mut body = json!({ "files": page });
    if start + PAGE < matching.len() {
        body["nextPageToken"] = json!((start + PAGE).to_string());
    }
    ok(body)
}

fn ranged(content: &[u8], range: Option<&String>) -> (u16, Vec<u8>) {
    let bounds = range
        .and_then(|r| r.strip_prefix("bytes="))
        .and_then(|r| r.split_once('-'))
        .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)));
    match bounds {
        Some((a, _)) if a >= content.len() => (416, Vec::new()),
        Some((a, b)) => (206, content[a..=b.min(content.len() - 1)].to_vec()),
        None => (200, content.to_vec()),
    }
}
