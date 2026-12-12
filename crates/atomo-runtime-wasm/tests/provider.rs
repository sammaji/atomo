//! `vfs-provider` components through a real kernel: the VFS conformance kit
//! against an in-memory provider guest, instance restarts after a trap, and
//! a provider guest that reaches a local web API through the brokered
//! `atomo:host/http`, its settings and `atomo:host/auth` tokens.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use atomo_auth::http::HttpOptions;
use atomo_auth::{AuthConfig, AuthPlugin};
use atomo_kernel::broker::MemorySecrets;
use atomo_kernel::{Kernel, KernelConfig, PluginState, SecretStore, Tier};
use atomo_runtime_wasm::{WasmConfig, WasmHost};
use atomo_vfs::conformance::{self, Fixture, Options};
use atomo_vfs::{Url, Vfs, WriteOptions};
use parking_lot::Mutex;
use serde_json::json;

fn repo(p: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(p)
}

fn fixture(name: &str) -> PathBuf {
    repo(&format!("crates/atomo-runtime-wasm/tests/fixtures/{name}"))
}

fn loopback_http() -> HttpOptions {
    HttpOptions {
        allow_loopback_http: true,
        ..Default::default()
    }
}

struct App {
    kernel: Kernel,
    vfs: Arc<Vfs>,
    secrets: Arc<MemorySecrets>,
    _cache: tempfile::TempDir,
}

/// A kernel with the VFS, sign-in and the WASM host; `plugin` is loaded from
/// its fixture directory at dev tier and consented to.
fn start(plugin: &str, id: &str) -> App {
    let cache = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecrets::default());
    let host = WasmHost::new(WasmConfig {
        http: loopback_http(),
        ..Default::default()
    });
    let kernel = Kernel::builder(tokio::runtime::Handle::current())
        .config(KernelConfig {
            cache_dir: Some(cache.path().into()),
            ..Default::default()
        })
        .secret_store(secrets.clone())
        .native(atomo_vfs::VfsPlugin)
        .native(AuthPlugin::new(AuthConfig {
            http: loopback_http(),
            ..Default::default()
        }))
        .plugin_dir(fixture(plugin), Tier::Dev)
        .runtime_host(Arc::new(host))
        .start()
        .unwrap();
    kernel.consent(id, true).unwrap();
    assert_eq!(
        kernel.plugin_state(id),
        Some(PluginState::Active),
        "{:?}",
        kernel.registry().plugin(id)
    );
    let vfs = kernel.service::<Vfs>().unwrap();
    App {
        kernel,
        vfs,
        secrets,
        _cache: cache,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wasm_provider_passes_the_vfs_kit() {
    let app = start("mem-provider", "acme.mem");
    let cases = AtomicUsize::new(0);
    let vfs = app.vfs.clone();
    let report = conformance::run(
        || {
            let root = Url::parse(&format!(
                "wmem:///case-{}",
                cases.fetch_add(1, Ordering::Relaxed)
            ))
            .unwrap();
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(vfs.create_dir(&root))
            })
            .unwrap();
            Fixture {
                vfs: vfs.clone(),
                root,
                touch: None,
                guard: None,
            }
        },
        Options {
            trash: false,
            ..Default::default()
        },
    )
    .await;
    println!("{report:#?}");
    let skipped: Vec<&str> = report.skipped.iter().map(|(n, _)| *n).collect();
    assert_eq!(
        skipped,
        ["server-side-copy", "trash-restore", "native-watch"],
        "only what the provider cannot do is skipped"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trapped_provider_restarts_with_a_fresh_instance() {
    let app = start("mem-provider", "acme.mem");
    let vfs = &app.vfs;
    let kept = Url::parse("wmem:///kept.txt").unwrap();
    vfs.write(&kept, b"x".to_vec(), WriteOptions::create_new())
        .await
        .unwrap();
    let mut pending = vfs
        .open_writer("wmem:///pending.txt", WriteOptions::create_new())
        .await
        .unwrap();
    pending.write(b"lost".to_vec()).await.unwrap();
    let err = vfs.stat("wmem:///__panic").await.unwrap_err();
    assert!(err.to_string().contains("trapped"), "{err}");
    // A write into the dead instance fails without touching the new one.
    let err = pending.commit().await.unwrap_err();
    assert_eq!(err.code(), "unavailable", "{err}");
    assert!(err.to_string().contains("restarted"), "{err}");
    // The next call gets a new instance: the old one's state is gone.
    assert_eq!(vfs.stat(&kept).await.unwrap_err().code(), "not_found");
    vfs.write(&kept, b"y".to_vec(), WriteOptions::create_new())
        .await
        .unwrap();
    assert_eq!(vfs.read_to_end(&kept, 10).await.unwrap(), b"y");
    // Providers report what the guest said it can do.
    let caps = vfs.capabilities(&kept).unwrap();
    assert_eq!(caps.names(), ["write", "rename", "random-access"]);
}

/// What the web API saw: `(path, authorization header)`.
type Seen = Arc<Mutex<Vec<(String, Option<String>)>>>;

/// `GET /list` and ranged `GET /files/<name>` over two files.
fn web_api() -> (String, Seen) {
    let files: HashMap<&str, &[u8]> = HashMap::from([
        ("hello.txt", &b"hello world"[..]),
        ("tiny.bin", &b"abc"[..]),
    ]);
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let seen: Seen = Default::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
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
            log.lock()
                .push((path.clone(), headers.get("authorization").cloned()));
            let (status, body): (u16, Vec<u8>) = if path == "/list" {
                let mut names: Vec<_> = files.iter().collect();
                names.sort();
                let text: String = names
                    .iter()
                    .map(|(n, d)| format!("{n}\t{}\n", d.len()))
                    .collect();
                (200, text.into_bytes())
            } else if let Some(data) = path.strip_prefix("/files/").and_then(|n| files.get(n)) {
                let range = headers
                    .get("range")
                    .and_then(|r| r.strip_prefix("bytes="))
                    .and_then(|r| r.split_once('-'))
                    .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)));
                match range {
                    Some((a, _)) if a >= data.len() => (416, vec![]),
                    Some((a, b)) => (206, data[a..=b.min(data.len() - 1)].to_vec()),
                    None => (200, data.to_vec()),
                }
            } else {
                (404, vec![])
            };
            let mut out = &stream;
            let _ = write!(
                out,
                "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = out.write_all(&body);
        }
    });
    (base, seen)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_networked_provider_reaches_only_its_hosts() {
    let app = start("net-provider", "acme.web");
    let (k, vfs) = (&app.kernel, &app.vfs);
    let (base, seen) = web_api();
    k.set_setting("acme.web.baseUrl", Some(json!(base)))
        .unwrap();

    let listed = vfs.list_all("web:///").await.unwrap();
    let names: Vec<&str> = listed.iter().map(|e| &*e.name).collect();
    assert_eq!(names, ["hello.txt", "tiny.bin"]);
    assert!(listed.iter().all(|e| e.readonly), "a read-only provider");
    assert_eq!(
        vfs.read_to_end("web:///hello.txt", 100).await.unwrap(),
        b"hello world"
    );
    let mut reader = vfs.open_reader("web:///hello.txt").await.unwrap();
    assert_eq!(reader.read_at(6, 3).await.unwrap(), b"wor");
    assert!(reader.read_at(50, 3).await.unwrap().is_empty());
    assert_eq!(
        vfs.write("web:///new", vec![], WriteOptions::create_new())
            .await
            .unwrap_err()
            .code(),
        "unsupported"
    );

    // With a sign-in configured, requests carry the host-managed token.
    k.set_setting("acme.web.signIn", Some(json!("test")))
        .unwrap();
    let err = vfs.stat("web:///hello.txt").await.unwrap_err();
    assert!(err.to_string().contains("not signed in"), "{err}");
    let tokens = json!({ "accessToken": "tok-1", "scopes": ["files"] });
    app.secrets
        .set("atomo/acme.web", "auth/test", &tokens.to_string())
        .unwrap();
    vfs.stat("web:///hello.txt").await.unwrap();
    assert_eq!(
        seen.lock().last().unwrap(),
        &("/list".to_owned(), Some("Bearer tok-1".to_owned()))
    );

    // A host the user never consented to is refused before any traffic.
    k.set_setting("acme.web.baseUrl", Some(json!("https://example.com")))
        .unwrap();
    let before = seen.lock().len();
    let err = vfs.stat("web:///hello.txt").await.unwrap_err();
    assert_eq!(err.code(), "unavailable", "{err}");
    assert!(err.to_string().contains("not allowed"), "{err}");
    assert_eq!(seen.lock().len(), before);
    let log = k.broker().audit_log(Some("acme.web"), 100).unwrap();
    assert!(log
        .iter()
        .any(|e| e.right == "net" && e.decision == "deny" && e.resource == "example.com"));
    assert!(log
        .iter()
        .any(|e| e.right == "net" && e.decision == "allow" && e.resource.starts_with("127.0.0.1")));
}
