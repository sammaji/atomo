//! The conformance kits against the first-party WASM plugins (the committed
//! components; rebuild with `scripts/build-wasm-plugins.sh`).

use std::path::PathBuf;

use atomo_runtime_wasm::conformance;

fn repo(p: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(p)
}

#[tokio::test(flavor = "multi_thread")]
async fn archive_passes_the_container_kit() {
    let report = conformance::container::run(&repo("plugins/archive"))
        .await
        .unwrap();
    println!("{report}");
    assert!(report.ok(), "{report}");
}

/// The archive as built against API 0.1: components of the old container
/// world keep loading next to 0.2 ones.
#[tokio::test(flavor = "multi_thread")]
async fn an_api_0_1_container_still_passes_the_container_kit() {
    let report = conformance::container::run(&repo(
        "crates/atomo-runtime-wasm/tests/fixtures/archive-0.1",
    ))
    .await
    .unwrap();
    println!("{report}");
    assert!(report.ok(), "{report}");
}

#[tokio::test(flavor = "multi_thread")]
async fn image_thumbnailer_passes_the_thumbnailer_kit() {
    let report = conformance::thumbnailer::run(&repo("plugins/thumbnails-image"))
        .await
        .unwrap();
    println!("{report}");
    assert!(report.ok(), "{report}");
}

#[tokio::test(flavor = "multi_thread")]
async fn kits_refuse_the_wrong_world() {
    let err = conformance::container::run(&repo("plugins/thumbnails-image"))
        .await
        .unwrap_err();
    assert!(err.contains("implements"), "{err}");
}
