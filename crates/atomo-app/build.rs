use std::fmt::Write;
use std::path::Path;

fn main() {
    // An AppManifest makes our own commands deny-by-default too; the main
    // window's capability allows exactly these four.
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "kernel_hello",
            "kernel_call",
            "kernel_subscribe",
            "listing_rows",
        ]),
    ))
    .expect("tauri build");
    bundle_manifests();
}

/// Plugins without a Rust crate (frontend-only or declarative) are bundled by
/// embedding their manifests; the shell bundles their frontend code.
fn bundle_manifests() {
    let plugins = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    println!("cargo:rerun-if-changed={}", plugins.display());
    let mut dirs: Vec<_> = std::fs::read_dir(&plugins)
        .expect("plugins/")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.join("atomo-plugin.json").is_file() && !p.join("Cargo.toml").is_file())
        .collect();
    dirs.sort();
    bundle_wasm(&dirs);
    let mut out = String::from("&[\n");
    for dir in dirs {
        let manifest = dir.join("atomo-plugin.json").canonicalize().unwrap();
        println!("cargo:rerun-if-changed={}", manifest.display());
        if is_wasm(&std::fs::read_to_string(&manifest).unwrap()).is_some() {
            continue;
        }
        writeln!(
            out,
            "    include_str!({:?}),",
            manifest.display().to_string()
        )
        .unwrap();
    }
    out.push(']');
    let dest = Path::new(&std::env::var("OUT_DIR").unwrap()).join("bundled_manifests.rs");
    std::fs::write(dest, out).unwrap();
}

/// Whether a manifest's backend is a WASM component.
fn is_wasm(manifest: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(manifest).ok()?;
    let backend = v.get("backend")?;
    (backend.get("runtime")?.as_str()? == "wasm")
        .then(|| backend.get("module")?.as_str().map(str::to_owned))
        .flatten()
}

/// First-party WASM plugins (no Rust crate at the plugin root; the guest
/// crate lives in `guest/`) are bundled as (manifest, component bytes): the
/// components are built by `scripts/build-wasm-plugins.sh` and committed.
fn bundle_wasm(dirs: &[std::path::PathBuf]) {
    let mut out = String::from("&[\n");
    for dir in dirs {
        let manifest = dir.join("atomo-plugin.json").canonicalize().unwrap();
        let text = std::fs::read_to_string(&manifest).unwrap();
        let Some(module) = is_wasm(&text) else {
            continue;
        };
        let component = dir.join(&module);
        println!("cargo:rerun-if-changed={}", component.display());
        let Ok(component) = component.canonicalize() else {
            println!(
                "cargo:warning={} is missing (run scripts/build-wasm-plugins.sh); the plugin is not bundled",
                dir.join(&module).display()
            );
            continue;
        };
        writeln!(
            out,
            "    (include_str!({:?}), include_bytes!({:?}) as &[u8]),",
            manifest.display().to_string(),
            component.display().to_string()
        )
        .unwrap();
    }
    out.push(']');
    let dest = Path::new(&std::env::var("OUT_DIR").unwrap()).join("bundled_wasm.rs");
    std::fs::write(dest, out).unwrap();
}
