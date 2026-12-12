//! Copying out of an archive goes through `atomo.ops` like any copy: the `zip:` source is read-only, so the planner streams it (no
//! server-side copy across schemes), and a *move* out of it is refused when
//! planned, without touching the archive or leaving partial targets.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use atomo_kernel::{CallContext, Invocation, InvocationSource, Kernel, PluginState, Tier};
use atomo_runtime_wasm::conformance::zipgen::{Method, ZipBuilder};
use atomo_runtime_wasm::{WasmConfig, WasmHost};
use atomo_vfs::{uri, Url};
use serde_json::{json, Value};

fn repo(p: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(p)
}

fn start(rt: &tokio::runtime::Handle, cache: &std::path::Path) -> Kernel {
    Kernel::builder(rt.clone())
        .config(atomo_kernel::KernelConfig {
            cache_dir: Some(cache.into()),
            ..Default::default()
        })
        .native(atomo_vfs::VfsPlugin)
        .native(atomo_fs_local::FsLocalPlugin)
        .native(atomo_types::TypesPlugin)
        .native(atomo_ops::OpsPlugin)
        .plugin_dir(repo("plugins/archive"), Tier::Core)
        .runtime_host(Arc::new(WasmHost::new(WasmConfig::default())))
        .start()
        .unwrap()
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

/// Run an ops command and follow its job to a terminal state.
async fn run(kernel: &Kernel, command: &str, args: Value, resources: Vec<String>) -> Value {
    let started = kernel
        .execute_command(command, args, gesture(resources))
        .await
        .unwrap_or_else(|e| panic!("{command}: {e:?}"));
    let job = started["jobId"].as_str().expect("a job").to_owned();
    for _ in 0..1000 {
        let snap = kernel
            .call(CallContext::default(), "jobs.get", json!({ "jobId": job }))
            .await
            .unwrap();
        match snap["state"].as_str().unwrap_or("") {
            "completed" | "failed" | "cancelled" | "needsConfirmation" | "needsResolution"
            | "waitingForDecision" => return snap,
            _ => tokio::time::sleep(Duration::from_millis(10)).await,
        }
    }
    panic!("job {job} did not finish");
}

fn guide() -> Vec<u8> {
    (0..30_000u32)
        .flat_map(|i| format!("line {i}\n").into_bytes())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn copy_out_of_a_zip_and_refuse_to_move_out_of_it() {
    let cache = tempfile::tempdir().unwrap();
    let kernel = start(&tokio::runtime::Handle::current(), cache.path());
    assert_eq!(
        kernel.plugin_state("atomo.archive"),
        Some(PluginState::Active),
        "{:?}",
        kernel
            .registry()
            .plugin("atomo.archive")
            .and_then(|p| p.error.clone())
    );

    let dir = tempfile::tempdir().unwrap();
    let zip_path = dir.path().join("bundle.zip");
    let mut z = ZipBuilder::new();
    z.file("readme.txt", b"hello from the archive", Method::Stored)
        .file("docs/guide.md", &guide(), Method::Deflate)
        .file("docs/deep/x.bin", &[7u8; 5000], Method::Deflate);
    let zip_bytes = z.finish();
    std::fs::write(&zip_path, &zip_bytes).unwrap();
    let out = dir.path().join("out");
    std::fs::create_dir(&out).unwrap();

    let outer = Url::from_file_path(&zip_path).unwrap();
    let inside = |inner: &str| {
        uri::container_uri("zip", &outer, inner)
            .unwrap()
            .to_string()
    };
    // Open detects the container the way the shell does.
    let root = kernel
        .call(
            CallContext::default(),
            "vfs.containerFor",
            json!({ "uri": outer.as_str() }),
        )
        .await
        .unwrap();
    assert_eq!(root["uri"], json!(inside("/")));

    let target = Url::from_directory_path(&out).unwrap().to_string();
    // The plan streams bytes out of the container (no server-side copy).
    let plan = kernel
        .execute_command(
            "atomo.ops.copyTo",
            json!({ "target": target, "dryRun": true }),
            gesture(vec![inside("/readme.txt")]),
        )
        .await
        .unwrap();
    assert_eq!(
        plan["plan"]["steps"][0]["action"]["strategy"], "stream",
        "{plan:#}"
    );
    let snap = run(
        &kernel,
        "atomo.ops.copyTo",
        json!({ "target": target }),
        vec![inside("/readme.txt"), inside("/docs")],
    )
    .await;
    assert_eq!(snap["state"], "completed", "{snap:#}");
    assert_eq!(
        std::fs::read(out.join("readme.txt")).unwrap(),
        b"hello from the archive"
    );
    assert_eq!(std::fs::read(out.join("docs/guide.md")).unwrap(), guide());
    assert_eq!(
        std::fs::read(out.join("docs/deep/x.bin")).unwrap(),
        vec![7u8; 5000]
    );

    // A move out of a read-only container fails without side effects.
    let moved_to = dir.path().join("moved");
    std::fs::create_dir(&moved_to).unwrap();
    let snap = run(
        &kernel,
        "atomo.ops.moveTo",
        json!({
            "target": Url::from_directory_path(&moved_to).unwrap().to_string(),
            "onError": "abort",
        }),
        vec![inside("/readme.txt")],
    )
    .await;
    // Refused when planned, before anything is copied, naming the source.
    assert_eq!(snap["state"], "failed", "{snap:#}");
    assert_eq!(snap["failure"]["code"], "unsupported", "{snap:#}");
    let message = snap["failure"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("read-only") && message.contains("bundle.zip!/readme.txt"),
        "{snap:#}"
    );
    assert_eq!(snap["progress"]["itemsDone"], 0, "{snap:#}");
    assert_eq!(
        std::fs::read(&zip_path).unwrap(),
        zip_bytes,
        "the archive is untouched"
    );
    assert_eq!(
        std::fs::read_dir(&moved_to).unwrap().count(),
        0,
        "no partial target is left behind"
    );
}
