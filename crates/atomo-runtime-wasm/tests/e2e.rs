//! End to end through a real kernel: the first-party WASM plugins loaded
//! from their package directories by the runtime host, ZIP browsing through
//! `Vfs` and `Listings` (nested archives included), `vfs.containerFor`, and
//! thumbnails of files inside an archive from the WASM generator.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use atomo_kernel::{CallContext, EventSink, Kernel, PluginState, Tier};
use atomo_listing::Listings;
use atomo_protocol::{ListingEvent, ListingSpec, OpenParams, Row};
use atomo_runtime_wasm::conformance::zipgen::{Method, ZipBuilder};
use atomo_runtime_wasm::{WasmConfig, WasmHost};
use atomo_thumbnails::Thumbnails;
use atomo_vfs::{uri, Url, Vfs};
use parking_lot::Mutex;
use serde_json::{json, Value};

fn repo(p: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(p)
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([x as u8, y as u8, 99]));
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

struct App {
    kernel: Kernel,
    host: WasmHost,
    dir: tempfile::TempDir,
    _cache: tempfile::TempDir,
}

fn start(rt: &tokio::runtime::Handle) -> App {
    let cache = tempfile::tempdir().unwrap();
    let host = WasmHost::new(WasmConfig::default());
    let kernel = Kernel::builder(rt.clone())
        .config(atomo_kernel::KernelConfig {
            cache_dir: Some(cache.path().into()),
            ..Default::default()
        })
        .native(atomo_vfs::VfsPlugin)
        .native(atomo_fs_local::FsLocalPlugin)
        .native(atomo_types::TypesPlugin)
        .native(atomo_listing::ListingPlugin)
        .native(atomo_thumbnails::ThumbnailsPlugin)
        .plugin_dir(repo("plugins/archive"), Tier::Core)
        .plugin_dir(repo("plugins/thumbnails-image"), Tier::Core)
        .runtime_host(Arc::new(host.clone()))
        .start()
        .unwrap();
    App {
        kernel,
        host,
        dir: tempfile::tempdir().unwrap(),
        _cache: cache,
    }
}

fn sample_zip() -> Vec<u8> {
    let mut inner = ZipBuilder::new();
    inner.file("deep/pic.png", &png(300, 200), Method::Stored);
    let mut z = ZipBuilder::new();
    z.file("photos/a.png", &png(640, 480), Method::Deflate)
        .file("photos/b.png", &png(32, 32), Method::Stored)
        .file("notes.txt", b"inside the zip", Method::Deflate)
        .file("../escape.txt", b"zip slip", Method::Stored)
        .file("inner.zip", &inner.finish(), Method::Stored);
    z.finish()
}

async fn list(kernel: &Kernel, dir: &str) -> Result<Vec<Row>, String> {
    let listings = kernel.service::<Listings>().unwrap();
    let events: Arc<Mutex<Vec<ListingEvent>>> = Default::default();
    let sink_events = events.clone();
    let sink: EventSink = Arc::new(move |v: Value| {
        if let Ok(e) = serde_json::from_value::<ListingEvent>(v) {
            sink_events.lock().push(e);
        }
    });
    listings
        .open(
            OpenParams {
                uri: dir.into(),
                spec: ListingSpec::default(),
            },
            sink,
        )
        .map_err(|e| e.to_string())?;
    for _ in 0..500 {
        {
            let ev = events.lock();
            if let Some(ListingEvent::Error { message }) = ev.last() {
                return Err(message.clone());
            }
            if ev
                .iter()
                .any(|e| matches!(e, ListingEvent::Complete { .. }))
            {
                let rows = ev
                    .iter()
                    .rev()
                    .find_map(|e| match e {
                        ListingEvent::Reset { rows: Some(r), .. } => Some(r.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                return Ok(rows);
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Err("the listing did not complete".into())
}

#[tokio::test(flavor = "multi_thread")]
async fn browsing_a_zip_end_to_end() {
    let app = start(&tokio::runtime::Handle::current());
    let k = &app.kernel;
    for id in ["atomo.archive", "atomo.thumbnails-image"] {
        assert_eq!(
            k.plugin_state(id),
            Some(PluginState::Active),
            "{id}: {:?}",
            k.registry().plugin(id).and_then(|p| p.error.clone())
        );
    }
    let zip_path = app.dir.path().join("photos.zip");
    std::fs::write(&zip_path, sample_zip()).unwrap();
    let file = Url::from_file_path(&zip_path).unwrap();

    // Double-click detection.
    let found = k
        .call(
            CallContext::default(),
            "vfs.containerFor",
            json!({ "uri": file.as_str() }),
        )
        .await
        .unwrap();
    let root = found["uri"].as_str().unwrap().to_owned();
    assert_eq!(root, format!("zip:{file}!/"));
    let not = k
        .call(
            CallContext::default(),
            "vfs.containerFor",
            json!({ "uri": Url::from_directory_path(app.dir.path()).unwrap().as_str() }),
        )
        .await
        .unwrap();
    assert!(not["uri"].is_null());

    // The listing engine over the container; the hostile name is dropped.
    let rows = list(k, &root).await.unwrap();
    let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["photos", "inner.zip", "notes.txt"], "{names:?}");
    let photos = list(k, &format!("{root}photos")).await.unwrap();
    assert_eq!(photos.len(), 2);

    let vfs = k.service::<Vfs>().unwrap();
    let notes = format!("{root}notes.txt");
    assert_eq!(
        vfs.read_to_end(&notes, 1024).await.unwrap(),
        b"inside the zip"
    );
    let stat = k
        .call(CallContext::default(), "vfs.stat", json!({ "uri": notes }))
        .await
        .unwrap();
    assert_eq!(stat["size"], json!(14.0));
    assert_eq!(stat["readonly"], json!(true));

    // Nested: zip:zip:file:///…/photos.zip!/inner.zip!/deep
    let inner_file = Url::parse(&format!("{root}inner.zip")).unwrap();
    let inner_found = k
        .call(
            CallContext::default(),
            "vfs.containerFor",
            json!({ "uri": inner_file.as_str() }),
        )
        .await
        .unwrap();
    let nested = inner_found["uri"].as_str().unwrap().to_owned();
    assert!(nested.starts_with("zip:zip:file:"), "{nested}");
    let deep = list(k, &format!("{nested}deep")).await.unwrap();
    assert_eq!(
        deep.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["pic.png"]
    );

    // Read-only: writes are refused by the router.
    let w = vfs
        .write(format!("{root}new.txt"), b"x".to_vec(), Default::default())
        .await;
    assert!(w.is_err());

    // Thumbnails of files inside archives come from the WASM generator.
    let thumbs = k.service::<Thumbnails>().unwrap();
    let target = uri::canonicalize(&format!("{root}photos/a.png")).unwrap();
    let entry = vfs.stat(&target).await.unwrap();
    assert_eq!(
        thumbs
            .generators_for(&target, &entry)
            .first()
            .map(String::as_str),
        Some("atomo.thumbnails-image.raster")
    );
    for t in [target.to_string(), format!("{nested}deep/pic.png")] {
        let mut ready = k.events().subscribe(vec!["thumbnails.ready".into()]);
        let first = k
            .call(
                CallContext::default(),
                "thumbnails.request",
                json!({ "uris": [t], "size": 128 }),
            )
            .await
            .unwrap();
        let mut state = first[0]["state"].as_str().unwrap().to_owned();
        let mut url = first[0]["url"].as_str().map(str::to_owned);
        while state == "pending" {
            let msg = tokio::time::timeout(Duration::from_secs(20), ready.recv())
                .await
                .expect("thumbnail in time")
                .unwrap();
            let v = serde_json::to_value(msg).unwrap();
            let item = &v["event"]["payload"]["items"][0];
            state = item["state"].as_str().unwrap_or("").to_owned();
            url = item["url"].as_str().map(str::to_owned);
        }
        assert_eq!(state, "ready", "{t}");
        let key = url.unwrap().rsplit('/').next().unwrap().to_owned();
        let (bytes, ct) = thumbs.bytes(&key).await.unwrap();
        let img = image::load_from_memory(&bytes).unwrap();
        assert!(img.width() <= 256 && img.height() <= 256 && ct.starts_with("image/"));
    }
    let stats = app.host.runtime("atomo.thumbnails-image").unwrap().stats();
    assert!(stats.calls >= 2 && stats.traps == 0, "{stats:?}");

    // Disabling the plugin takes the scheme away.
    k.set_enabled("atomo.archive", false).unwrap();
    assert!(vfs.provider("zip").is_none());
    assert!(vfs.stat(&notes).await.is_err());
}
