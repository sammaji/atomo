use std::sync::Arc;
use std::time::Duration;

use atomo_fs_memory::MemFs;
use atomo_kernel::{CallContext, Kernel, Tier};
use atomo_types::TypesPlugin;
use atomo_vfs::{Vfs, VfsPlugin};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::grants::is_token;
use atomo_types::Types;

fn setup() -> (MemFs, Preview) {
    let mem = MemFs::new();
    let vfs = Arc::new(Vfs::new());
    vfs.register(Arc::new(mem.clone()));
    (mem, Preview::new(vfs, Arc::new(Types::builtin())))
}

fn body(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i % 251) as u8).collect()
}

#[tokio::test]
async fn open_mints_scoped_urls_and_serves_whole_files() {
    let (mem, p) = setup();
    let u = mem.seed_file("/dir/My Clip.txt", "hello world");
    let opened = p.open(u.as_str()).await.unwrap();
    assert!(is_token(&opened.token));
    assert_eq!(
        opened.url,
        host_url(SCHEME, &format!("{}/My%20Clip.txt", opened.token))
    );
    assert_eq!(opened.mime, "text/plain");
    assert_eq!(opened.entry.size, 11.0);
    // Unguessable and unique.
    assert_ne!(p.open(u.as_str()).await.unwrap().token, opened.token);

    for windows in [false, true] {
        let url = host_url_for(SCHEME, &format!("{}/x.txt", opened.token), windows);
        let r = p.handle(&url, None, false).await;
        assert_eq!(r.status, 200);
        assert_eq!(r.body, b"hello world");
        assert_eq!(r.header("content-length"), Some("11"));
        assert_eq!(r.header("Accept-Ranges"), Some("bytes"));
        assert_eq!(r.header("Cache-Control"), Some("no-store"));
        assert_eq!(r.header("X-Content-Type-Options"), Some("nosniff"));
        assert_eq!(r.header("Content-Security-Policy"), Some(CONTENT_CSP));
        assert_eq!(r.header("Content-Type"), Some("text/plain"));
    }
    let head = p.serve(&opened.token, None, true).await;
    assert_eq!((head.status, head.body.len()), (200, 0));
    assert_eq!(head.header("Content-Length"), Some("11"));

    // Directories are not previewable through a capability URL.
    mem.seed_dir("/d");
    assert_eq!(
        p.open(mem.uri("/d").as_str()).await.unwrap_err().code,
        "isADirectory"
    );
}

#[tokio::test]
async fn hostile_content_is_sandboxed() {
    let (mem, p) = setup();
    let u = mem.seed_file("/x.svg", "<svg><script>alert(1)</script></svg>");
    let t = p.open(u.as_str()).await.unwrap();
    let r = p.serve(&t.token, None, false).await;
    assert_eq!(r.header("Content-Type"), Some("image/svg+xml"));
    let csp = r.header("Content-Security-Policy").unwrap();
    assert!(csp.contains("default-src 'none'") && csp.contains("sandbox"));
    // Sniffed when the name says nothing.
    let png = mem.seed_file("/noext", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec());
    assert_eq!(p.open(png.as_str()).await.unwrap().mime, "image/png");
}

#[tokio::test]
async fn tokens_close_expire_and_die_with_the_file() {
    let (mem, p) = setup();
    let u = mem.seed_file("/a.bin", body(10));
    let t = p.open(u.as_str()).await.unwrap().token;
    assert!(p.close(&t));
    assert!(!p.close(&t));
    assert_eq!(p.serve(&t, None, false).await.status, 404);

    // Unknown and malformed tokens.
    assert_eq!(p.serve(&"0".repeat(32), None, false).await.status, 404);
    assert_eq!(p.serve("../etc", None, false).await.status, 404);
    assert_eq!(
        p.handle("atomo-fs://localhost/", None, false).await.status,
        404
    );

    // Idle expiry; use keeps a token alive.
    p.set_idle_timeout(Duration::from_millis(80));
    let t = p.open(u.as_str()).await.unwrap().token;
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(p.serve(&t, None, true).await.status, 200);
    }
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(p.serve(&t, None, false).await.status, 404);
    let _ = p.open(u.as_str()).await.unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(p.sweep(), 1);
    assert_eq!(p.grant_count(), 0);

    // Revoked once the file is gone.
    p.set_idle_timeout(DEFAULT_IDLE);
    let t = p.open(u.as_str()).await.unwrap().token;
    let vfs = p.vfs.clone();
    vfs.delete(&u, false, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(p.serve(&t, None, false).await.status, 404);
    assert_eq!(p.uri_of(&t), None);
    // Even if it comes back.
    mem.seed_file("/a.bin", body(10));
    assert_eq!(p.serve(&t, None, false).await.status, 404);
}

#[tokio::test]
async fn ranges() {
    let (mem, p) = setup();
    let data = body(3000);
    let u = mem.seed_file("/v.mp4", data.clone());
    let t = p.open(u.as_str()).await.unwrap().token;
    let get = |r: &'static str| {
        let t = t.clone();
        let p = &p;
        async move { p.serve(&t, Some(r), false).await }
    };

    let r = get("bytes=0-").await;
    assert_eq!(r.status, 206);
    assert_eq!(r.body, data);
    assert_eq!(r.header("Content-Range"), Some("bytes 0-2999/3000"));
    assert_eq!(r.header("Content-Length"), Some("3000"));
    assert_eq!(r.header("Content-Type"), Some("video/mp4"));

    let r = get("bytes=-500").await;
    assert_eq!(r.body, data[2500..]);
    assert_eq!(r.header("Content-Range"), Some("bytes 2500-2999/3000"));

    let r = get("bytes=-99999").await;
    assert_eq!((r.status, r.body.len()), (206, 3000));

    let r = get("bytes=10-19").await;
    assert_eq!(r.body, data[10..20]);
    assert_eq!(r.header("Content-Range"), Some("bytes 10-19/3000"));

    let r = get("bytes=2990-5000").await;
    assert_eq!(r.body, data[2990..]);

    for bad in ["bytes=3000-", "bytes=-0", "bytes=9-1", "nonsense"] {
        let r = get(bad).await;
        assert_eq!(r.status, 416, "{bad}");
        assert!(r.body.is_empty());
        assert_eq!(r.header("Content-Range"), Some("bytes */3000"), "{bad}");
    }

    let head = p.serve(&t, Some("bytes=100-199"), true).await;
    assert_eq!((head.status, head.body.len()), (206, 0));
    assert_eq!(head.header("Content-Range"), Some("bytes 100-199/3000"));
    assert_eq!(head.header("Content-Length"), Some("100"));
}

#[tokio::test]
async fn responses_are_capped() {
    let (mem, p) = setup();
    let big = body(3 << 20);
    let u = mem.seed_file("/big.mov", big.clone());
    let t = p.open(u.as_str()).await.unwrap().token;
    let r = p.serve(&t, Some("bytes=0-"), false).await;
    assert_eq!(r.status, 206);
    assert_eq!(r.body.len() as u64, http::MAX_CHUNK);
    assert_eq!(
        r.header("Content-Range").unwrap(),
        format!("bytes 0-{}/{}", http::MAX_CHUNK - 1, big.len())
    );
    let r = p.serve(&t, Some("bytes=2000000-"), false).await;
    assert_eq!(r.body, big[2_000_000..2_000_000 + (1 << 20)]);

    // Without Range: whole up to MAX_WHOLE (an <img> can't page)…
    let r = p.serve(&t, None, false).await;
    assert_eq!((r.status, r.body.len()), (200, big.len()));
    // …and the first chunk beyond it.
    let huge = mem.seed_file("/huge.mkv", vec![7u8; http::MAX_WHOLE as usize + 1]);
    let t = p.open(huge.as_str()).await.unwrap().token;
    let r = p.serve(&t, None, false).await;
    assert_eq!(r.status, 206);
    assert_eq!(r.body.len() as u64, http::MAX_CHUNK);
}

const PACK: &str = r#"{
  "manifestVersion": 1, "id": "acme.viewers", "version": "1.0.0", "displayName": "Viewers", "description": "Test previewers.",
  "publisher": "acme", "engines": { "atomo": "^0.1.0" },
  "contributes": {
    "atomo.preview/previewers": [
      { "id": "acme.text", "title": "Text", "selector": { "mimeTypes": ["text/*"] }, "render": "in-realm", "maxSize": 100 },
      { "id": "acme.md", "title": "Markdown", "selector": { "extensions": ["md"] }, "render": "webview", "surfaces": ["pane"] },
      { "id": "acme.hex", "title": "Hex", "selector": { "kinds": ["file"] }, "priority": "fallback", "render": "in-realm", "streaming": true, "maxSize": 1 },
      { "id": "acme.bad", "title": "Bad", "selector": { "globs": ["["] }, "render": "in-realm" }
    ]
  }
}"#;

#[tokio::test]
async fn resolve_ranks_previewers_with_associations() {
    let kernel = Kernel::builder(tokio::runtime::Handle::current())
        .native(VfsPlugin)
        .native(TypesPlugin)
        .native(PreviewPlugin)
        .manifest(PACK, Tier::Community)
        .start()
        .unwrap();
    let registry = kernel.registry();
    for id in ["atomo.preview", "acme.viewers"] {
        let info = registry.plugin(id).unwrap();
        assert_eq!(info.error, None, "{id}: {:?}", info.warnings);
    }
    let mem = MemFs::with_scheme("tmem");
    kernel
        .service::<Vfs>()
        .unwrap()
        .register(Arc::new(mem.clone()));
    let md = mem.seed_file("/notes/readme.md", "# hi");
    let call = |m: &'static str, p: Value| {
        let k = kernel.clone();
        async move { k.call(CallContext::default(), m, p).await }
    };
    let ids = |v: &Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap().to_owned())
            .collect()
    };

    let out = call("preview.resolve", json!({ "uri": md.as_str() }))
        .await
        .unwrap();
    assert_eq!(ids(&out), ["acme.md", "acme.text", "acme.hex"]);
    assert_eq!(out[0]["isDefault"], true);
    assert_eq!(out[0]["render"], "webview");
    assert_eq!(out[0]["surfaces"], json!(["pane"]));
    assert_eq!(out[1]["surfaces"], json!(["pane", "quicklook", "tab"]));
    assert_eq!(out[1]["tooLarge"], false);
    assert_eq!(out[2]["tooLarge"], false, "streaming ignores maxSize");
    assert_eq!(out[0]["plugin"], "acme.viewers");

    let big = mem.seed_file("/big.txt", vec![b'a'; 500]);
    let out = call("preview.resolve", json!({ "uri": big.as_str() }))
        .await
        .unwrap();
    assert_eq!(ids(&out), ["acme.text", "acme.hex"]);
    assert_eq!(out[0]["tooLarge"], true);

    kernel
        .set_setting(ASSOCIATIONS_SETTING, Some(json!({ "*.md": "acme.hex" })))
        .unwrap();
    let preview = kernel.service::<Preview>().unwrap();
    let mut tries = 0;
    loop {
        let out = preview.resolve(md.as_str()).await.unwrap();
        if out[0].id == "acme.hex" {
            assert!(out[0].associated);
            break;
        }
        tries += 1;
        assert!(tries < 100, "association never applied");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // open/close round trip through the protocol.
    let opened = call("preview.open", json!({ "uri": md.as_str() }))
        .await
        .unwrap();
    let token = opened["token"].as_str().unwrap();
    assert_eq!(opened["mime"], "text/markdown");
    assert_eq!(opened["entry"]["name"], "readme.md");
    assert_eq!(
        call("preview.close", json!({ "token": token }))
            .await
            .unwrap(),
        json!(true)
    );
    assert_eq!(
        call("preview.open", json!({ "uri": "tmem:///nope" }))
            .await
            .unwrap_err()
            .code,
        "not_found"
    );
}
