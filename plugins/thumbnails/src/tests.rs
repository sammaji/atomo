use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use atomo_fs_memory::MemFs;
use atomo_kernel::{CallContext, EventMessage, Kernel};
use atomo_types::TypesPlugin;
use atomo_vfs::VfsPlugin;
use image::{DynamicImage, RgbImage, RgbaImage};
use serde_json::json;
use tokio::sync::Semaphore;

use std::sync::Arc;

use atomo_preview::http;
use atomo_types::Types;
use atomo_vfs::{Entry, Url, Vfs};
use parking_lot::Mutex;

use crate::*;

fn png(w: u32, h: u32, alpha: bool) -> Vec<u8> {
    let img = if alpha {
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(w, h, image::Rgba([1, 2, 3, 128])))
    } else {
        DynamicImage::ImageRgb8(RgbImage::from_pixel(w, h, image::Rgb([200, 10, 10])))
    };
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A scriptable generator.
struct Mock {
    calls: AtomicUsize,
    active: AtomicUsize,
    peak: AtomicUsize,
    order: Mutex<Vec<String>>,
    gate: Option<Semaphore>,
    delay: Duration,
    fail: bool,
}

impl Mock {
    fn new() -> Mock {
        Mock {
            calls: AtomicUsize::new(0),
            active: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            order: Mutex::new(Vec::new()),
            gate: None,
            delay: Duration::ZERO,
            fail: false,
        }
    }
    fn gated() -> Mock {
        Mock {
            gate: Some(Semaphore::new(0)),
            ..Mock::new()
        }
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl Generator for Mock {
    fn id(&self) -> &str {
        "test.mock"
    }
    fn version(&self) -> u32 {
        1
    }
    fn generate<'a>(&'a self, input: &'a GenInput) -> BoxFuture<'a, Result<Thumb, ThumbError>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.order.lock().push(input.entry.name.to_string());
            let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(now, Ordering::SeqCst);
            struct Done<'a>(&'a AtomicUsize);
            impl Drop for Done<'_> {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Ordering::SeqCst);
                }
            }
            let _done = Done(&self.active);
            if let Some(gate) = &self.gate {
                gate.acquire().await.unwrap().forget();
            }
            tokio::time::sleep(self.delay).await;
            if self.fail {
                return Err(ThumbError::Decode("broken".into()));
            }
            Ok(Thumb::new(png(2, 2, false)))
        })
    }
}

fn mock_spec() -> GeneratorSpec {
    serde_json::from_value(json!({ "id": "test.mock", "selector": { "kinds": ["file"] } })).unwrap()
}

struct Harness {
    mem: MemFs,
    thumbs: Thumbnails,
    events: Arc<Mutex<Vec<ThumbResult>>>,
}

impl Harness {
    fn new(config: Config, mock: Arc<Mock>) -> Harness {
        Self::with_mem(MemFs::new(), config, mock)
    }

    fn with_mem(mem: MemFs, config: Config, mock: Arc<Mock>) -> Harness {
        let vfs = Arc::new(Vfs::new());
        vfs.register(Arc::new(mem.clone()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let (thumbs, driver) = Thumbnails::new(
            vfs,
            Arc::new(Types::builtin()),
            Config {
                local_schemes: vec!["mem".into()],
                coalesce: Duration::from_millis(1),
                ..config
            },
            move |items| sink.lock().extend(items),
        );
        tokio::spawn(driver);
        thumbs.register(mock);
        thumbs.set_specs(vec![mock_spec()]);
        Harness {
            mem,
            thumbs,
            events,
        }
    }

    async fn request(&self, names: &[&str], priority: i32) -> Vec<ThumbResult> {
        let uris = names.iter().map(|n| self.uri(n)).collect();
        self.thumbs.request(uris, 128, 1, priority).await
    }

    fn uri(&self, name: &str) -> String {
        self.mem.uri(&format!("/{name}")).to_string()
    }

    async fn wait_events(&self, n: usize) -> Vec<ThumbResult> {
        for _ in 0..500 {
            if self.events.lock().len() >= n {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let ev = self.events.lock().clone();
        assert!(ev.len() >= n, "expected {n} events, got {ev:?}");
        ev
    }

    async fn idle(&self) {
        for _ in 0..500 {
            if self.thumbs.backlog() == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("backlog never drained");
    }
}

fn key_of(url: &str) -> String {
    http::request_path(SCHEME, url).unwrap()[0].clone()
}

#[test]
fn keys_and_buckets() {
    assert_eq!(bucket(1), 128);
    assert_eq!(bucket(128), 128);
    assert_eq!(bucket(129), 256);
    assert_eq!(bucket(700), 1024);
    assert_eq!(bucket(5000), 1024);
    assert_eq!(edge(256, 2), 512);
    assert_eq!(edge(1024, 3), cache::MAX_EDGE);
    assert_eq!(edge(128, 9), 384);
    let k = cache::thumb_key("mem:///a", 1, 128, 1, "g", 1);
    assert!(cache::is_key(&k));
    assert_eq!(k, cache::thumb_key("mem:///a", 1, 128, 1, "g", 1));
    for other in [
        cache::thumb_key("mem:///b", 1, 128, 1, "g", 1),
        cache::thumb_key("mem:///a", 2, 128, 1, "g", 1),
        cache::thumb_key("mem:///a", 1, 256, 1, "g", 1),
        cache::thumb_key("mem:///a", 1, 128, 2, "g", 1),
        cache::thumb_key("mem:///a", 1, 128, 1, "h", 1),
        cache::thumb_key("mem:///a", 1, 128, 1, "g", 2),
    ] {
        assert_ne!(k, other);
    }
    assert!(!cache::is_key("../../etc/passwd"));
    assert_eq!(
        thumb_url(&k),
        http::host_url_for(SCHEME, &k, http::windows_form())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn memory_and_disk_hits_and_version_invalidation() {
    let dir = tempfile::tempdir().unwrap();
    let config = || Config {
        disk_dir: Some(dir.path().to_owned()),
        ..Config::default()
    };
    let mock = Arc::new(Mock::new());
    let h = Harness::new(config(), mock.clone());
    h.mem.seed_file("/a.png", "x");

    let r = h.request(&["a.png"], 0).await;
    assert_eq!(r[0].state, ThumbState::Pending);
    assert_eq!(r[0].uri, h.uri("a.png"));
    let ev = h.wait_events(1).await;
    assert_eq!(ev[0].state, ThumbState::Ready);
    assert_eq!((ev[0].size, ev[0].scale), (128, 1));
    let url = ev[0].url.clone().unwrap();

    // Memory hit: ready at once, nothing regenerated.
    let r = h.request(&["a.png"], 0).await;
    assert_eq!(r[0].state, ThumbState::Ready);
    assert_eq!(r[0].url.as_deref(), Some(url.as_str()));
    assert_eq!(mock.calls(), 1);
    let (bytes, ct) = h.thumbs.bytes(&key_of(&url)).await.unwrap();
    assert_eq!(ct, "image/png");
    assert_eq!(bytes, png(2, 2, false));
    let served = h.thumbs.handle(&url, false).await;
    assert_eq!(served.status, 200);
    assert_eq!(
        served.header("Cache-Control"),
        Some("public, max-age=31536000, immutable")
    );
    assert_eq!(served.header("Content-Type"), Some("image/png"));
    assert_eq!(
        h.thumbs
            .handle("atomo-thumb://localhost/nope", false)
            .await
            .status,
        404
    );
    // Another size is another thumbnail.
    let r = h.thumbs.request(vec![h.uri("a.png")], 128, 2, 0).await;
    assert_eq!(r[0].state, ThumbState::Pending);
    h.wait_events(2).await;

    // Disk hit from a fresh instance (a restart).
    let mock2 = Arc::new(Mock::new());
    let h2 = Harness::with_mem(h.mem.clone(), config(), mock2.clone());
    let r = h2.request(&["a.png"], 0).await;
    assert_eq!(r[0].state, ThumbState::Ready);
    assert_eq!(r[0].url.as_deref(), Some(url.as_str()));
    assert_eq!(h2.thumbs.bytes(&key_of(&url)).await.unwrap().0, bytes);
    assert_eq!(mock2.calls(), 0);

    // New content, new version, new key.
    h.mem.seed_file("/a.png", "changed");
    let r = h2.request(&["a.png"], 0).await;
    assert_eq!(r[0].state, ThumbState::Pending);
    let ev = h2.wait_events(1).await;
    assert_ne!(ev[0].url.as_deref(), Some(url.as_str()));
    assert_eq!(mock2.calls(), 1);

    // Not a file, missing, invalid: none.
    h.mem.seed_dir("/d");
    let r = h2
        .thumbs
        .request(vec![h.uri("d"), h.uri("missing"), "::".into()], 128, 1, 0)
        .await;
    assert!(r.iter().all(|r| r.state == ThumbState::None), "{r:?}");
}

#[test]
fn disk_cache_evicts_least_recently_used() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache::Cache::new(1 << 20, Some(dir.path().to_owned()), 1 << 30);
    let keys: Vec<String> = (0..5)
        .map(|i| cache::thumb_key("k", i, 128, 1, "g", 1))
        .collect();
    let base = SystemTime::now() - Duration::from_secs(1000);
    for (i, k) in keys.iter().enumerate() {
        cache.put(k, Thumb::new(vec![i as u8; 1000]), true);
        let path = dir.path().join("thumbs").join(&k[..2]).join(k);
        let f = std::fs::File::options().append(true).open(path).unwrap();
        f.set_modified(base + Duration::from_secs(i as u64 * 10))
            .unwrap();
    }
    assert_eq!(cache.evict_now(), 5000);
    // Reading the oldest makes it young.
    let fresh = cache::Cache::new(1 << 20, Some(dir.path().to_owned()), 1 << 30);
    assert!(fresh.get(&keys[0]).is_some());
    fresh.set_disk_max(2500);
    assert_eq!(fresh.evict_now(), 2000);
    let left: Vec<bool> = keys.iter().map(|k| fresh.contains(k)).collect();
    // keys[0] is in fresh's memory either way; check the disk through a third instance.
    let third = cache::Cache::new(1 << 20, Some(dir.path().to_owned()), 1 << 30);
    let on_disk: Vec<bool> = keys.iter().map(|k| third.contains(k)).collect();
    assert_eq!(on_disk, [true, false, false, false, true], "{left:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn failures_are_negative_cached_per_version() {
    let dir = tempfile::tempdir().unwrap();
    let config = || Config {
        disk_dir: Some(dir.path().to_owned()),
        ..Config::default()
    };
    let mock = Arc::new(Mock {
        fail: true,
        ..Mock::new()
    });
    let h = Harness::new(config(), mock.clone());
    h.mem.seed_file("/bad.png", "x");
    assert_eq!(
        h.request(&["bad.png"], 0).await[0].state,
        ThumbState::Pending
    );
    let ev = h.wait_events(1).await;
    assert_eq!((ev[0].state, ev[0].url.clone()), (ThumbState::None, None));
    assert_eq!(h.request(&["bad.png"], 0).await[0].state, ThumbState::None);
    assert_eq!(mock.calls(), 1);

    // Persisted: a restart doesn't retry either.
    let mock2 = Arc::new(Mock::new());
    let h2 = Harness::with_mem(h.mem.clone(), config(), mock2.clone());
    assert_eq!(h2.request(&["bad.png"], 0).await[0].state, ThumbState::None);
    assert_eq!(mock2.calls(), 0);

    // A new version is tried again.
    h.mem.seed_file("/bad.png", "fixed");
    assert_eq!(
        h2.request(&["bad.png"], 0).await[0].state,
        ThumbState::Pending
    );
    assert_eq!(h2.wait_events(1).await[0].state, ThumbState::Ready);
}

#[tokio::test(flavor = "multi_thread")]
async fn deadline_gives_up() {
    let mock = Arc::new(Mock {
        delay: Duration::from_secs(5),
        ..Mock::new()
    });
    let h = Harness::new(
        Config {
            deadline: Duration::from_millis(50),
            ..Config::default()
        },
        mock,
    );
    h.mem.seed_file("/slow.png", "x");
    h.request(&["slow.png"], 0).await;
    assert_eq!(h.wait_events(1).await[0].state, ThumbState::None);
}

#[tokio::test]
async fn ranks_generators() {
    let mem = MemFs::new();
    let vfs = Arc::new(Vfs::new());
    vfs.register(Arc::new(mem.clone()));
    let (thumbs, _driver) =
        Thumbnails::new(vfs, Arc::new(Types::builtin()), Config::default(), |_| {});
    thumbs.register(Arc::new(ImageGenerator));
    thumbs.register(Arc::new(OsGenerator::default()));
    let mut specs = builtin_specs();
    // A contribution without a registered implementation never runs.
    specs.push(
        serde_json::from_value(json!({ "id": "acme.wasm", "selector": { "extensions": ["png"] } }))
            .unwrap(),
    );
    thumbs.set_specs(specs);
    let gens = |uri: &str, size: u64| {
        let url = Url::parse(uri).unwrap();
        let name = url.path_segments().unwrap().next_back().unwrap().to_owned();
        thumbs.generators_for(&url, &Entry::file(name, size))
    };
    assert_eq!(gens("mem:///a.png", 10), [IMAGE_GENERATOR]);
    assert_eq!(gens("file:///p/a.PNG", 10), [IMAGE_GENERATOR, OS_GENERATOR]);
    assert_eq!(gens("file:///p/a.heic", 10), [OS_GENERATOR]);
    assert_eq!(gens("file:///p/clip.mov", 10), [OS_GENERATOR]);
    assert_eq!(gens("file:///p/doc.pdf", 10), [OS_GENERATOR]);
    // Over the image generator's maxSize: only the fallback remains.
    assert_eq!(gens("file:///p/huge.png", 100 << 20), [OS_GENERATOR]);
    assert!(gens("file:///p/a.txt", 10).is_empty());
    assert!(gens("mem:///a.heic", 10).is_empty());

    // End to end: no generator, no thumbnail.
    mem.seed_file("/notes.txt", "hi");
    let r = thumbs
        .request(vec![mem.uri("/notes.txt").to_string()], 64, 1, 0)
        .await;
    assert_eq!(r[0].state, ThumbState::None);
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut c = kind.to_vec();
    c.extend_from_slice(data);
    out.extend_from_slice(&crc32(&c).to_be_bytes());
    out
}

#[test]
fn image_generator_renders_and_rejects_bombs() {
    // Opaque → JPEG, fit into the edge, aspect kept.
    let t = render_image(&png(300, 150, false), 128).unwrap();
    assert_eq!(t.content_type, "image/jpeg");
    let img = image::load_from_memory(&t.bytes).unwrap();
    assert_eq!((img.width(), img.height()), (128, 64));
    // Alpha → PNG; small images are not upscaled.
    let t = render_image(&png(20, 10, true), 128).unwrap();
    assert_eq!(t.content_type, "image/png");
    let img = image::load_from_memory(&t.bytes).unwrap();
    assert_eq!((img.width(), img.height()), (20, 10));

    // A PNG header claiming 100000×100000 pixels: refused before allocating.
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&100_000u32.to_be_bytes());
    ihdr.extend_from_slice(&100_000u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut bomb = b"\x89PNG\r\n\x1a\n".to_vec();
    bomb.extend(chunk(b"IHDR", &ihdr));
    bomb.extend(chunk(
        b"IDAT",
        &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
    ));
    bomb.extend(chunk(b"IEND", &[]));
    let started = std::time::Instant::now();
    assert!(matches!(
        render_image(&bomb, 128),
        Err(ThumbError::Decode(_))
    ));
    assert!(started.elapsed() < Duration::from_secs(1));
    // Within the dimension cap but over the allocation cap.
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&16_000u32.to_be_bytes());
    ihdr.extend_from_slice(&16_000u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut bomb = b"\x89PNG\r\n\x1a\n".to_vec();
    bomb.extend(chunk(b"IHDR", &ihdr));
    bomb.extend(chunk(b"IEND", &[]));
    assert!(matches!(
        render_image(&bomb, 128),
        Err(ThumbError::Decode(_))
    ));

    assert!(matches!(
        render_image(b"definitely not an image", 128),
        Err(ThumbError::NotApplicable(_))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn image_generator_caps_input_size() {
    let mem = MemFs::new();
    let vfs = Arc::new(Vfs::new());
    vfs.register(Arc::new(mem.clone()));
    let uri = mem.seed_file("/a.png", png(4, 4, false));
    let input = GenInput {
        entry: vfs.stat(&uri).await.unwrap(),
        uri,
        edge: 128,
        max_input: Some(10),
        vfs,
    };
    assert_eq!(
        ImageGenerator.generate(&input).await.unwrap_err(),
        ThumbError::TooLarge
    );
    let input = GenInput {
        max_input: None,
        ..input
    };
    assert_eq!(
        ImageGenerator.generate(&input).await.unwrap().content_type,
        "image/jpeg"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn queue_orders_by_priority_then_recency_and_cancels() {
    let mock = Arc::new(Mock::gated());
    let h = Harness::new(
        Config {
            max_concurrency: 1,
            ..Config::default()
        },
        mock.clone(),
    );
    for n in ["a", "b", "c", "d", "e", "f"] {
        h.mem.seed_file(&format!("/{n}.png"), n);
    }
    h.request(&["a.png"], 0).await;
    while mock.calls() == 0 {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    // a runs (blocked); the rest queue up.
    h.request(&["b.png", "c.png"], 0).await;
    h.request(&["e.png"], 5).await;
    h.request(&["d.png"], 0).await;
    h.request(&["f.png"], 0).await;
    // f scrolled away; asking again for b bumps it as the newest request.
    assert_eq!(h.thumbs.cancel(&[h.uri("f.png")]), 1);
    h.request(&["b.png"], 0).await;
    mock.gate.as_ref().unwrap().add_permits(100);
    h.idle().await;
    assert_eq!(
        *mock.order.lock(),
        ["a.png", "e.png", "b.png", "d.png", "c.png"]
    );
    let ev = h.wait_events(5).await;
    assert!(ev.iter().all(|e| e.uri != h.uri("f.png")));
    assert_eq!(
        ev.len(),
        5,
        "b is generated once and announced once: {ev:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_aborts_running_generation() {
    let mock = Arc::new(Mock::gated());
    let h = Harness::new(
        Config {
            max_concurrency: 1,
            ..Config::default()
        },
        mock.clone(),
    );
    h.mem.seed_file("/a.png", "a");
    h.mem.seed_file("/b.png", "b");
    h.request(&["a.png"], 0).await;
    while mock.calls() == 0 {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(h.thumbs.cancel(&[h.uri("a.png")]), 1);
    // The slot frees up without a.png ever finishing.
    h.request(&["b.png"], 0).await;
    while mock.calls() < 2 {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    mock.gate.as_ref().unwrap().add_permits(10);
    let ev = h.wait_events(1).await;
    h.idle().await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(h.events.lock().len(), 1);
    assert_eq!(ev[0].uri, h.uri("b.png"));
    // Asked again later, it is generated after all.
    assert_eq!(h.request(&["a.png"], 0).await[0].state, ThumbState::Pending);
    assert_eq!(h.wait_events(2).await[1].uri, h.uri("a.png"));
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrency_is_capped_globally() {
    let mock = Arc::new(Mock {
        delay: Duration::from_millis(30),
        ..Mock::new()
    });
    let h = Harness::new(
        Config {
            max_concurrency: 3,
            ..Config::default()
        },
        mock.clone(),
    );
    let names: Vec<String> = (0..12).map(|i| format!("f{i}.png")).collect();
    for n in &names {
        h.mem.seed_file(&format!("/{n}"), n.clone());
    }
    let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    h.request(&refs, 0).await;
    h.wait_events(12).await;
    assert_eq!(mock.peak.load(Ordering::SeqCst), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn per_scheme_cap_for_remote_schemes() {
    let mock = Arc::new(Mock {
        delay: Duration::from_millis(30),
        ..Mock::new()
    });
    let mem = MemFs::new();
    let vfs = Arc::new(Vfs::new());
    vfs.register(Arc::new(mem.clone()));
    let (thumbs, driver) = Thumbnails::new(
        vfs,
        Arc::new(Types::builtin()),
        Config {
            max_concurrency: 8,
            remote_concurrency: 2,
            local_schemes: vec![],
            coalesce: Duration::from_millis(1),
            ..Config::default()
        },
        |_| {},
    );
    tokio::spawn(driver);
    thumbs.register(mock.clone());
    thumbs.set_specs(vec![mock_spec()]);
    let uris: Vec<String> = (0..8)
        .map(|i| mem.seed_file(&format!("/r{i}.png"), "x").to_string())
        .collect();
    thumbs.request(uris, 128, 1, 0).await;
    while mock.calls() < 8 || thumbs.backlog() > 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(mock.peak.load(Ordering::SeqCst), 2);
}

#[test]
fn freedesktop_cache_is_validated() {
    let dir = tempfile::tempdir().unwrap();
    let uri = "file:///home/u/a%20b.jpg";
    let name = freedesktop::file_name(uri);
    assert_eq!(name.len(), 36);
    let mut thumb = b"\x89PNG\r\n\x1a\n".to_vec();
    thumb.extend(chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]));
    thumb.extend(chunk(b"tEXt", b"Thumb::URI\0file:///home/u/a%20b.jpg"));
    thumb.extend(chunk(b"tEXt", b"Thumb::MTime\x001700000000"));
    thumb.extend(chunk(b"IEND", &[]));
    std::fs::create_dir_all(dir.path().join("large")).unwrap();
    std::fs::write(dir.path().join("large").join(&name), &thumb).unwrap();
    assert_eq!(
        freedesktop::lookup_in(dir.path(), uri, 1_700_000_000, 128).as_deref(),
        Some(thumb.as_slice())
    );
    assert_eq!(
        freedesktop::lookup_in(dir.path(), uri, 1_700_000_001, 128),
        None
    );
    assert!(!freedesktop::valid(&thumb, "file:///other", 1_700_000_000));
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_end_to_end() {
    let kernel = Kernel::builder(tokio::runtime::Handle::current())
        .native(VfsPlugin)
        .native(TypesPlugin)
        .native(ThumbnailsPlugin)
        .start()
        .unwrap();
    let info = kernel.registry();
    let info = info.plugin("atomo.thumbnails").unwrap();
    assert_eq!(info.error, None, "{:?}", info.warnings);
    assert_eq!(kernel.setting(DISK_MAX_SETTING), Some(json!(536_870_912)));
    let mem = MemFs::with_scheme("tmem");
    kernel
        .service::<Vfs>()
        .unwrap()
        .register(Arc::new(mem.clone()));
    let uri = mem.seed_file("/photo.png", png(400, 300, false));
    let mut events = kernel.events().subscribe(vec![READY_EVENT.into()]);

    let r = kernel
        .call(
            CallContext::default(),
            "thumbnails.request",
            json!({ "uris": [uri.as_str()], "size": 100, "scale": 2, "priority": 1 }),
        )
        .await
        .unwrap();
    assert_eq!(r[0]["state"], "pending");
    let Some(EventMessage::Event { event }) =
        tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap()
    else {
        panic!("no event")
    };
    let items: Vec<ThumbResult> = serde_json::from_value(event.payload["items"].clone()).unwrap();
    assert_eq!(event.source, "atomo.thumbnails");
    assert_eq!(items[0].state, ThumbState::Ready);
    let url = items[0].url.clone().unwrap();
    let thumbs = kernel.service::<Thumbnails>().unwrap();
    let (bytes, ct) = thumbs.bytes(&key_of(&url)).await.unwrap();
    assert_eq!(ct, "image/jpeg");
    let img = image::load_from_memory(&bytes).unwrap();
    assert_eq!((img.width(), img.height()), (256, 192));

    let n = kernel
        .call(
            CallContext::default(),
            "thumbnails.cancel",
            json!({ "uris": [uri.as_str()] }),
        )
        .await
        .unwrap();
    assert_eq!(n, json!(0));
}
