//! Runtime tests against `tests/fixtures/misbehave.wasm` (a thumbnailer that
//! misbehaves on request; rebuild with `scripts/build-wasm-plugins.sh`) and
//! tiny WAT components for the component check.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use atomo_kernel::atomo_manifest::Manifest;
use atomo_vfs::{BoxFuture, Entry, FileReader, VfsResult};
use serde_json::json;

use super::*;
use crate::bindings::thumbnailer::exports::atomo::thumbnails::generator::{
    Image, Request, ThumbnailError,
};
use crate::convert::to_wit;
use crate::imports::BlobState;

pub const MISBEHAVE: &[u8] = include_bytes!("../tests/fixtures/misbehave.wasm");

/// A reader over bytes in memory.
pub struct BytesReader(pub Entry, pub Arc<Vec<u8>>);

impl FileReader for BytesReader {
    fn entry(&self) -> &Entry {
        &self.0
    }
    fn read_at(&mut self, offset: u64, len: usize) -> BoxFuture<'_, VfsResult<Vec<u8>>> {
        let start = (offset as usize).min(self.1.len());
        let end = start.saturating_add(len).min(self.1.len());
        let out = self.1[start..end].to_vec();
        Box::pin(async move { Ok(out) })
    }
}

fn manifest(id: &str, backend: serde_json::Value) -> Manifest {
    Manifest::parse(
        &json!({
            "manifestVersion": 1,
            "id": id,
            "version": "0.1.0",
            "displayName": id,
            "description": "test",
            "engines": { "atomo": "^0.1.0" },
            "backend": backend,
            "dependencies": { "atomo.thumbnails": "^0.1.0" },
        })
        .to_string(),
    )
    .unwrap()
}

fn thumbnailer_manifest(limits: serde_json::Value) -> Manifest {
    manifest(
        "test.misbehave",
        json!({
            "runtime": "wasm",
            "module": "backend/misbehave.wasm",
            "implements": ["atomo:thumbnails/generator@0.1.0"],
            "limits": limits,
        }),
    )
}

fn host() -> (WasmHost, Arc<parking_lot::Mutex<Vec<String>>>) {
    let (log, lines) = memory_log();
    let host = WasmHost::new(WasmConfig {
        log,
        ..WasmConfig::default()
    });
    host.bundle("test.misbehave", MISBEHAVE);
    (host, lines)
}

fn load(host: &WasmHost, limits: serde_json::Value) -> Arc<PluginRuntime> {
    let package = host.inspect(&thumbnailer_manifest(limits), None).unwrap();
    host.load(&package, None, tokio::runtime::Handle::current())
        .unwrap()
}

async fn generate(
    rt: &Arc<PluginRuntime>,
    name: &str,
    content: &[u8],
) -> Result<Result<Image, ThumbnailError>, GuestError> {
    let entry = Entry::file(name, content.len() as u64);
    let reader = BytesReader(entry.clone(), Arc::new(content.to_vec()));
    let blob = BlobState::new(Box::new(reader), Some(content.len() as u64), None);
    let req = Request {
        item: to_wit(&entry, None),
        max_width: 64,
        max_height: 64,
        scale: 1.0,
    };
    thumbnail::run_generate(rt, Some(name.to_owned()), blob, req).await
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_a_guest() {
    let (host, _) = host();
    let rt = load(&host, json!({}));
    let img = generate(&rt, "ok.png", b"\x2a rest")
        .await
        .unwrap()
        .unwrap();
    assert_eq!((img.width, img.height), (1, 1));
    assert_eq!(img.data, vec![0x2a, 0x2a, 0x2a, 255]);
    assert!(matches!(
        generate(&rt, "unsupported", b"").await,
        Ok(Err(ThumbnailError::UnsupportedFormat))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn epoch_deadline_traps_an_infinite_loop() {
    let (host, _) = host();
    let rt = load(&host, json!({ "callTimeoutMs": 200 }));
    rt.prepared().await.unwrap();
    let started = Instant::now();
    let err = generate(&rt, "loop", b"").await.unwrap_err();
    let took = started.elapsed();
    assert!(
        matches!(err, GuestError::Deadline { ref plugin, timeout } if plugin == "test.misbehave" && timeout == Duration::from_millis(200)),
        "{err}"
    );
    assert!(took < Duration::from_millis(1500), "took {took:?}");
    // The plugin still works for other inputs.
    assert!(generate(&rt, "ok", b"x").await.unwrap().is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn memory_cap_traps() {
    let (host, _) = host();
    let rt = load(&host, json!({ "memoryMiB": 32 }));
    let err = generate(&rt, "oom", b"").await.unwrap_err();
    assert_eq!(
        err,
        GuestError::Memory {
            plugin: "test.misbehave".into(),
            mib: 32
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn host_quota_is_enforced() {
    let (log, _) = memory_log();
    let host = WasmHost::new(WasmConfig {
        log,
        quotas: Quotas {
            max_read_per_call: 8 << 20,
            ..Quotas::default()
        },
        ..WasmConfig::default()
    });
    host.bundle("test.misbehave", MISBEHAVE);
    let rt = load(&host, json!({}));
    let content = vec![7u8; 2 << 20];
    let err = generate(&rt, "quota", &content).await.unwrap_err();
    assert!(
        matches!(err, GuestError::Quota { ref message, .. } if message.contains("read quota")),
        "{err}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn log_lines_are_rate_limited() {
    let (host, lines) = host();
    let rt = load(&host, json!({}));
    generate(&rt, "log", b"").await.unwrap().unwrap();
    let lines = lines.lock();
    assert_eq!(
        lines.len(),
        Quotas::default().max_log_lines_per_call as usize + 1
    );
    assert!(
        lines[0].starts_with("test.misbehave info line 0"),
        "{:?}",
        lines[0]
    );
    assert!(lines.last().unwrap().contains("rate limit"));
}

#[tokio::test(flavor = "multi_thread")]
async fn traps_poison_the_input_then_back_off_the_plugin() {
    let (host, _) = host();
    let rt = load(&host, json!({}));
    let first = generate(&rt, "panic", b"").await.unwrap_err();
    assert!(
        matches!(first, GuestError::Trap { ref message, .. } if message.contains("asked to panic")),
        "the guest's panic message is attributed: {first}"
    );
    assert!(generate(&rt, "panic", b"").await.unwrap_err().is_trap());
    // Same input a third time: refused without running (poison pill).
    assert!(matches!(
        generate(&rt, "panic", b"").await,
        Err(GuestError::Poisoned { .. })
    ));
    // Other inputs still run.
    assert!(generate(&rt, "fine", b"x").await.unwrap().is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn repeated_traps_back_off() {
    let (host, _) = host();
    let rt = load(&host, json!({ "memoryMiB": 16 }));
    // Three traps in the window (the third on another input).
    for name in ["oom", "oom", "panic"] {
        assert!(generate(&rt, name, b"").await.unwrap_err().is_trap());
    }
    let err = generate(&rt, "ok", b"x").await.unwrap_err();
    assert!(matches!(err, GuestError::BackingOff { .. }), "{err}");
    assert_eq!(rt.stats().traps, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn precompiled_artifacts_are_reused() {
    let dir = tempfile::tempdir().unwrap();
    let (host, _) = host();
    let package = host
        .inspect(&thumbnailer_manifest(json!({})), None)
        .unwrap();
    let rt = host
        .load(
            &package,
            Some(dir.path().into()),
            tokio::runtime::Handle::current(),
        )
        .unwrap();
    rt.prepared().await.unwrap();
    let first = rt.stats();
    assert!(!first.cache_hit && first.compiled.is_some());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

    // A new host (a restart): no recompilation, the artifact is mapped.
    let (host2, _) = self::host();
    let started = Instant::now();
    let package = host2
        .inspect(&thumbnailer_manifest(json!({})), None)
        .unwrap();
    let rt2 = host2
        .load(
            &package,
            Some(dir.path().into()),
            tokio::runtime::Handle::current(),
        )
        .unwrap();
    rt2.prepared().await.unwrap();
    let took = started.elapsed();
    let second = rt2.stats();
    assert!(second.cache_hit && second.compiled.is_none());
    eprintln!(
        "compile {:?}; cached activation (check + load + link) {took:?}",
        first.compiled.unwrap()
    );
    assert!(generate(&rt2, "ok", b"x").await.unwrap().is_ok());
}

fn component(wat: &str) -> Vec<u8> {
    wat::parse_str(wat).unwrap()
}

#[test]
fn component_check() {
    let implements = vec!["atomo:thumbnails/generator@0.1.0".to_owned()];
    // The real guest passes and imports only its world (plus WASI std).
    let (world, surface) = check::check(MISBEHAVE, &implements).unwrap();
    assert_eq!(world, World::Thumbnailer);
    assert!(surface
        .imports
        .iter()
        .any(|i| i.starts_with("atomo:host/blobs@")));
    assert!(!surface
        .imports
        .iter()
        .any(|i| i.starts_with("wasi:filesystem")));

    let exports_generator =
        r#"(instance $i) (export "atomo:thumbnails/generator@0.1.0" (instance $i))"#;
    let sockets = component(&format!(
        r#"(component (import "wasi:sockets/tcp@0.2.0" (instance)) {exports_generator})"#
    ));
    let err = check::check(&sockets, &implements).unwrap_err();
    assert!(
        matches!(&err, CheckError::ForbiddenImport { import, .. } if import == "wasi:sockets/tcp@0.2.0"),
        "{err}"
    );
    let fs = component(&format!(
        r#"(component (import "wasi:filesystem/preopens@0.2.3" (instance)) {exports_generator})"#
    ));
    assert!(matches!(
        check::check(&fs, &implements),
        Err(CheckError::ForbiddenImport { .. })
    ));
    let settings = component(&format!(
        r#"(component (import "atomo:host/settings@0.1.0" (instance)) {exports_generator})"#
    ));
    assert!(matches!(
        check::check(&settings, &implements),
        Err(CheckError::ForbiddenImport { .. })
    ));
    let newer_api = component(&format!(
        r#"(component (import "atomo:host/log@0.2.0" (instance)) {exports_generator})"#
    ));
    assert!(matches!(
        check::check(&newer_api, &implements),
        Err(CheckError::ForbiddenImport { .. })
    ));

    let empty = component("(component)");
    assert_eq!(
        check::check(&empty, &implements).unwrap_err(),
        CheckError::MissingExport("atomo:thumbnails/generator@0.1.0".into())
    );
    let core = wat::parse_str("(module)").unwrap();
    assert!(matches!(
        check::check(&core, &implements),
        Err(CheckError::NotAComponent(_))
    ));
    assert!(matches!(
        check::check(b"not wasm", &implements),
        Err(CheckError::Malformed(_))
    ));
    assert!(matches!(
        check::world_for(&["acme:x/y@1.0.0".into()]),
        Err(CheckError::Implements(_))
    ));
    assert!(matches!(
        check::world_for(&["atomo:thumbnails/generator@1.0.0".into()]),
        Err(CheckError::Implements(_))
    ));
    assert!(matches!(
        check::world_for(&[
            "atomo:thumbnails/generator@0.1.0".into(),
            "atomo:vfs/container@0.1.0".into()
        ]),
        Err(CheckError::Implements(_))
    ));
    assert!(
        check::check_contributions(World::Thumbnailer, [&"atomo.vfs/containers".to_owned()])
            .is_err()
    );
    assert!(check::check_contributions(
        World::Thumbnailer,
        [
            &"atomo.thumbnails/generators".to_owned(),
            &"settings".to_owned()
        ]
    )
    .is_ok());
}

#[test]
fn module_paths_stay_inside_the_package() {
    let dir = Path::new("/pkg");
    assert_eq!(
        module_path(dir, "backend/x.wasm").unwrap(),
        Path::new("/pkg/backend/x.wasm")
    );
    for bad in ["../x.wasm", "/etc/x.wasm", "backend/../../x.wasm"] {
        assert!(module_path(dir, bad).is_err(), "{bad}");
    }
}
