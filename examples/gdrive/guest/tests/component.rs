//! The built component (`backend/gdrive.wasm`, from `build.sh`) in a real
//! kernel with the VFS, sign-in, ops and the WASM host, against a local
//! mock of the Drive API.
//!
//! The plugin is loaded from a copy of its folder whose manifest also
//! declares the API base URL setting and allows the loopback host: the
//! shipped manifest has neither, so the real plugin only reaches Google.

mod mock_drive;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use atomo_auth::http::HttpOptions;
use atomo_auth::{AuthConfig, AuthPlugin};
use atomo_kernel::broker::MemorySecrets;
use atomo_kernel::{
    CallContext, Invocation, InvocationSource, Kernel, KernelConfig, PluginState, SecretStore, Tier,
};
use atomo_runtime_wasm::{WasmConfig, WasmHost};
use atomo_vfs::conformance::{self, Fixture, Options};
use atomo_vfs::{Url, Vfs, WriteOptions};
use serde_json::{json, Value};

use mock_drive::{big, Seen, TOKEN};

const PLUGIN: &str = "example.gdrive";
const API_BASE: &str = "example.gdrive.apiBase";

fn example_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The plugin folder with a test manifest: the base URL setting, and
/// `127.0.0.1` among the `net` hosts.
fn test_package(into: &Path) -> PathBuf {
    let src = example_dir();
    let wasm = src.join("backend/gdrive.wasm");
    assert!(
        wasm.is_file(),
        "{} is missing: run examples/gdrive/build.sh",
        wasm.display()
    );
    let dir = into.join("gdrive");
    for sub in ["backend", "frontend"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    std::fs::copy(&wasm, dir.join("backend/gdrive.wasm")).unwrap();
    std::fs::write(dir.join("frontend/index.js"), "export default {};\n").unwrap();
    let text = std::fs::read_to_string(src.join("atomo-plugin.json")).unwrap();
    let mut manifest: Value = serde_json::from_str(&text).unwrap();
    manifest["contributes"]["settings"][API_BASE] =
        json!({ "type": "string", "default": "", "description": "Test-only API base URL" });
    manifest["permissions"]["required"][0]["hosts"]
        .as_array_mut()
        .unwrap()
        .push(json!("127.0.0.1"));
    std::fs::write(dir.join("atomo-plugin.json"), manifest.to_string()).unwrap();
    dir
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
    seen: Seen,
    _dirs: Vec<tempfile::TempDir>,
}

impl App {
    /// Store a sign-in the way `auth.authorize` would (no expiry, so no
    /// refresh is attempted).
    fn sign_in(&self, token: &str) {
        let scopes = [
            "openid",
            "email",
            "https://www.googleapis.com/auth/drive.readonly",
        ];
        let tokens = json!({ "accessToken": token, "scopes": scopes, "account": "me@example.com" });
        self.secrets
            .set(
                &format!("atomo/{PLUGIN}"),
                "auth/google",
                &tokens.to_string(),
            )
            .unwrap();
    }

    fn requests(&self, pattern: &str) -> usize {
        self.seen
            .lock()
            .iter()
            .filter(|(p, _)| p.contains(pattern))
            .count()
    }
}

fn start() -> App {
    let (cache, plugins) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let package = test_package(plugins.path());
    let secrets = Arc::new(MemorySecrets::default());
    let kernel = Kernel::builder(tokio::runtime::Handle::current())
        .config(KernelConfig {
            cache_dir: Some(cache.path().into()),
            ..Default::default()
        })
        .secret_store(secrets.clone())
        .native(atomo_vfs::VfsPlugin)
        .native(atomo_fs_local::FsLocalPlugin)
        .native(atomo_types::TypesPlugin)
        .native(atomo_ops::OpsPlugin)
        .native(AuthPlugin::new(AuthConfig {
            http: loopback_http(),
            ..Default::default()
        }))
        .plugin_dir(package, Tier::Dev)
        .runtime_host(Arc::new(WasmHost::new(WasmConfig {
            http: loopback_http(),
            ..Default::default()
        })))
        .start()
        .unwrap();
    kernel.consent(PLUGIN, true).unwrap();
    assert_eq!(
        kernel.plugin_state(PLUGIN),
        Some(PluginState::Active),
        "{:?}",
        kernel.registry().plugin(PLUGIN)
    );
    let (base, seen) = mock_drive::serve();
    kernel.set_setting(API_BASE, Some(json!(base))).unwrap();
    let vfs = kernel.service::<Vfs>().unwrap();
    App {
        kernel,
        vfs,
        secrets,
        seen,
        _dirs: vec![cache, plugins],
    }
}

fn code<T: std::fmt::Debug>(r: Result<T, atomo_vfs::VfsError>) -> &'static str {
    r.unwrap_err().code()
}

async fn names(vfs: &Vfs, dir: &str) -> Vec<String> {
    let mut names: Vec<String> = vfs
        .list_all(dir)
        .await
        .unwrap_or_else(|e| panic!("{dir}: {e}"))
        .into_iter()
        .map(|e| e.name.to_string())
        .collect();
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread")]
async fn browses_and_reads_a_drive() {
    let app = start();
    app.sign_in(TOKEN);
    let vfs = &app.vfs;

    assert_eq!(
        names(vfs, "gdrive:///").await,
        ["My Drive", "Shared drives", "Shared with me"]
    );
    // Every listing pages (two items per page); the form is left out, the
    // younger duplicate gets an ID suffix, the slash a look-alike.
    assert_eq!(
        names(vfs, "gdrive:///My%20Drive").await,
        [
            "Notes",
            "Plan.docx",
            "a\u{2215}b.txt",
            "big.bin",
            "busy.txt",
            "hello ~H2zzzz.txt",
            "hello.txt"
        ]
    );
    assert!(app.requests("pageToken=") >= 3);
    assert!(app
        .seen
        .lock()
        .iter()
        .all(|(_, auth)| auth.as_deref() == Some("Bearer tok-1")));

    let hello = vfs.stat("gdrive:///My%20Drive/hello.txt").await.unwrap();
    assert_eq!(
        (hello.size, hello.readonly, hello.is_dir()),
        (11, true, false)
    );
    assert_eq!(
        vfs.read_to_end("gdrive:///My%20Drive/hello%20~H2zzzz.txt", 100)
            .await
            .unwrap(),
        b"second"
    );
    assert_eq!(
        vfs.read_to_end("gdrive:///My%20Drive/Notes/deep.md", 100)
            .await
            .unwrap(),
        b"# deep"
    );
    assert_eq!(
        vfs.read_to_end("gdrive:///My%20Drive/a%E2%88%95b.txt", 100)
            .await
            .unwrap(),
        b"slash"
    );

    // Ranged reads: one request per range, empty past the end.
    let mut reader = vfs
        .open_reader("gdrive:///My%20Drive/big.bin")
        .await
        .unwrap();
    assert_eq!(reader.read_at(1000, 4).await.unwrap(), big()[1000..1004]);
    assert!(reader.read_at(5000, 4).await.unwrap().is_empty());
    assert_eq!(
        vfs.read_to_end("gdrive:///My%20Drive/big.bin", 10_000)
            .await
            .unwrap(),
        big()
    );

    // A Google Doc has no size until read, and reads as its export.
    let plan = vfs.stat("gdrive:///My%20Drive/Plan.docx").await.unwrap();
    assert!(plan.size_unknown, "{plan:?}");
    assert_eq!(app.requests("/export?"), 0, "stat exports nothing");
    assert_eq!(
        vfs.read_to_end("gdrive:///My%20Drive/Plan.docx", 100)
            .await
            .unwrap(),
        b"PK fake docx"
    );

    assert_eq!(
        names(vfs, "gdrive:///Shared%20with%20me").await,
        ["From Ann.pdf"]
    );
    assert_eq!(names(vfs, "gdrive:///Shared%20drives").await, ["Team"]);
    assert_eq!(
        names(vfs, "gdrive:///Shared%20drives/Team").await,
        ["team.txt"]
    );
    assert_eq!(
        vfs.read_to_end("gdrive:///Shared%20drives/Team/team.txt", 100)
            .await
            .unwrap(),
        b"team"
    );

    assert_eq!(
        code(vfs.stat("gdrive:///My%20Drive/missing").await),
        "not_found"
    );
    assert_eq!(code(vfs.stat("gdrive:///Elsewhere").await), "not_found");
    assert_eq!(
        code(
            vfs.write(
                "gdrive:///My%20Drive/new.txt",
                vec![],
                WriteOptions::create_new()
            )
            .await
        ),
        "unsupported"
    );
    // Rate limited: retried, then busy.
    assert_eq!(
        code(vfs.read_to_end("gdrive:///My%20Drive/busy.txt", 100).await),
        "busy"
    );
    assert_eq!(app.requests("/files/R1?alt=media"), 3);
}

/// The sidebar lists providers that are neither virtual nor unavailable.
#[tokio::test(flavor = "multi_thread")]
async fn is_listed_as_a_browsable_provider() {
    let app = start();
    let reported = app
        .kernel
        .call(CallContext::default(), "vfs.providers", json!({}))
        .await
        .unwrap();
    let list = reported.get("providers").unwrap_or(&reported);
    let gdrive = list
        .as_array()
        .and_then(|l| l.iter().find(|p| p["scheme"] == "gdrive"))
        .unwrap_or_else(|| panic!("{reported:#}"));
    assert_eq!(gdrive["label"], "Google Drive");
    assert_eq!(gdrive["icon"], "cloud");
    assert_eq!(gdrive["available"], true);
    assert_ne!(gdrive["virtual"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn asks_to_sign_in() {
    let app = start();
    let err = app.vfs.list_all("gdrive:///My%20Drive").await.unwrap_err();
    assert_eq!(err.code(), "unavailable", "{err}");
    assert!(err.to_string().contains("not signed in"), "{err}");
    assert_eq!(app.requests("/drive/v3/"), 0, "no request without a token");

    // A token Google refuses.
    app.sign_in("revoked");
    let err = app.vfs.list_all("gdrive:///My%20Drive").await.unwrap_err();
    assert!(err.to_string().contains("not signed in"), "{err}");

    // The root needs no request, signed in or not.
    assert_eq!(names(&app.vfs, "gdrive:///").await.len(), 3);
}

/// A command as the shell runs it from a context-menu gesture.
fn gesture(resources: Vec<String>) -> Invocation {
    Invocation {
        source: InvocationSource::Menu,
        trusted_gesture: true,
        caller: "user".into(),
        window: None,
        resources,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn copies_out_through_ops() {
    let app = start();
    app.sign_in(TOKEN);
    let out = tempfile::tempdir().unwrap();
    let target = Url::from_directory_path(out.path()).unwrap().to_string();
    let started = app
        .kernel
        .execute_command(
            "atomo.ops.copyTo",
            json!({ "target": target }),
            gesture(vec![
                "gdrive:///My%20Drive/Notes".into(),
                "gdrive:///My%20Drive/Plan.docx".into(),
                "gdrive:///My%20Drive/big.bin".into(),
            ]),
        )
        .await
        .unwrap();
    let job = started["jobId"].as_str().expect("a job").to_owned();
    let mut snap = Value::Null;
    for _ in 0..1000 {
        snap = app
            .kernel
            .call(CallContext::default(), "jobs.get", json!({ "jobId": job }))
            .await
            .unwrap();
        let terminal = [
            "completed",
            "failed",
            "cancelled",
            "needsConfirmation",
            "needsResolution",
            "waitingForDecision",
        ];
        if terminal.contains(&snap["state"].as_str().unwrap_or("")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(snap["state"], "completed", "{snap:#}");
    assert_eq!(
        std::fs::read(out.path().join("Notes/deep.md")).unwrap(),
        b"# deep"
    );
    assert_eq!(
        std::fs::read(out.path().join("Plan.docx")).unwrap(),
        b"PK fake docx"
    );
    assert_eq!(std::fs::read(out.path().join("big.bin")).unwrap(), big());
}

/// Every VFS conformance case needs writes except the watch bookkeeping:
/// that one runs; the rest are reported as skipped.
#[tokio::test(flavor = "multi_thread")]
async fn vfs_conformance_cases_for_a_read_only_provider() {
    let app = start();
    app.sign_in(TOKEN);
    let vfs = app.vfs.clone();
    let report = conformance::run(
        || Fixture {
            vfs: vfs.clone(),
            root: Url::parse("gdrive:///My%20Drive/Notes").unwrap(),
            touch: None,
            guard: None,
        },
        Options::default(),
    )
    .await;
    assert_eq!(report.passed, ["watch-refcount"], "{report:#?}");
}
