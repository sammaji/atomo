use atomo_kernel::{CallContext, Kernel, Tier};
use serde_json::{json, Value};

use super::*;

#[test]
fn builtin_table() {
    let t = Types::builtin();
    let check = |name: &str, mime: &str, kind: TypeKind| {
        let info = t.detect(name, false);
        assert_eq!((&*info.mime, info.kind), (mime, kind), "{name}");
    };
    check("photo.CR3", "image/x-canon-cr3", TypeKind::Image);
    check("IMG_0001.HEIC", "image/heic", TypeKind::Image);
    check("a.avif", "image/avif", TypeKind::Image);
    check("a.jxl", "image/jxl", TypeKind::Image);
    check("a.dng", "image/x-adobe-dng", TypeKind::Image);
    check("clip.mkv", "video/x-matroska", TypeKind::Video);
    check("song.flac", "audio/flac", TypeKind::Audio);
    check("report.pdf", "application/pdf", TypeKind::Document);
    check(
        "deck.pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        TypeKind::Document,
    );
    check(
        "backup.tar.gz",
        "application/x-compressed-tar",
        TypeKind::Archive,
    );
    check("x.gz", "application/gzip", TypeKind::Archive);
    check("font.woff2", "font/woff2", TypeKind::Font);
    check("model.glb", "model/gltf-binary", TypeKind::Model);
    check("main.rs", "text/x-rust", TypeKind::Code);
    check("app.tsx", "text/tsx", TypeKind::Code);
    check("Dockerfile", "text/x-dockerfile", TypeKind::Code);
    check("Dockerfile.dev", "text/x-dockerfile", TypeKind::Code);
    check("makefile", "text/x-makefile", TypeKind::Code);
    check("README", "text/x-readme", TypeKind::Text);
    check("README.md", "text/markdown", TypeKind::Text);
    check(".gitignore", "text/x-ignore", TypeKind::Code);
    check(".env.local", "text/x-dotenv", TypeKind::Code);
    check("Cargo.lock", "application/toml", TypeKind::Code);
    check(
        "setup.exe",
        "application/vnd.microsoft.portable-executable",
        TypeKind::Executable,
    );
    // mime_guess fallback for names the table doesn't know.
    check("page.xhtml", "application/xhtml+xml", TypeKind::Code);
    let guessed = t.detect("x.wmf", false);
    assert_eq!(
        (&*guessed.mime, guessed.kind),
        ("application/x-msmetafile", TypeKind::Other)
    );
    assert_eq!(guessed.extension.as_deref(), Some("wmf"));

    let info = t.detect("Archive.TAR.GZ", false);
    assert_eq!(info.extension.as_deref(), Some("tar.gz"));
    assert_eq!(&*info.group, "application");
    assert_eq!(&*info.description, "Gzipped tar archive");
    let dir = t.detect("photos.png", true);
    assert_eq!(
        (&*dir.mime, dir.kind, &*dir.group),
        ("inode/directory", TypeKind::Folder, "inode")
    );
    assert!(t.is_subtype("text/x-rust", "text/plain"));
    assert!(t.is_subtype("image/x-canon-cr3", "image/x-dcraw"));
    assert!(t.is_subtype("application/x-compressed-tar", "application/gzip"));
}

#[test]
fn builtin_table_is_consistent() {
    let defs = builtin_definitions();
    assert!(defs.len() > 200);
    let mut ids = std::collections::HashSet::new();
    for d in defs {
        assert!(ids.insert(&d.id), "duplicate id {}", d.id);
        assert!(
            d.extensions.iter().all(|e| e == &e.to_ascii_lowercase()),
            "{}",
            d.id
        );
    }
    // Every parent resolves to a known type.
    let t = Types::builtin();
    for d in defs {
        if let Some(p) = &d.parent {
            assert!(
                defs.iter().any(|o| &o.mime == p),
                "{}: unknown parent {p}",
                d.id
            );
            assert!(t.is_subtype(&d.mime, p));
        }
    }
}

#[test]
fn sniffing_when_unknown_or_ambiguous() {
    let t = Types::builtin();
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    assert_eq!(&*t.detect_with_prefix("noext", png).mime, "image/png");
    assert_eq!(&*t.detect_with_prefix("blob.dat", png).mime, "image/png");
    // A known, unambiguous name is trusted (no sniffing).
    assert_eq!(&*t.detect_with_prefix("a.jpg", png).mime, "image/jpeg");
    // `.ts`: TypeScript unless the bytes are binary.
    assert_eq!(
        &*t.detect_with_prefix("a.ts", b"#!/usr/bin/env node\nlet x = 1")
            .mime,
        "text/x-typescript"
    );
    let mut ts = vec![0u8; 600];
    for i in [0, 188, 376] {
        ts[i] = 0x47;
    }
    let mpeg = t.detect_with_prefix("a.ts", &ts);
    assert_eq!(&*mpeg.mime, "video/mp2t");
    assert_eq!(mpeg.extension.as_deref(), Some("ts"));
    assert_eq!(
        &*t.detect_with_prefix("run", b"#!/bin/sh\necho hi").mime,
        "application/x-shellscript"
    );
    assert_eq!(
        &*t.detect_with_prefix("notes", b"just words\n").mime,
        "text/plain"
    );
    assert_eq!(
        &*t.detect_with_prefix("blob", b"\0\x01\x02\x03").mime,
        "application/octet-stream"
    );
}

fn leak(v: Value) -> &'static str {
    Box::leak(v.to_string().into_boxed_str())
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_detects_and_merges_contributions() {
    // Another plugin overrides `md` and adds `blend`, after the built-ins.
    let pack = leak(json!({
        "manifestVersion": 1, "id": "acme.pack", "version": "1.0.0", "displayName": "Pack",
        "description": "", "engines": { "atomo": "^0.1.0" },
        "contributes": { "atomo.types/definitions": [
            { "id": "acme.md", "extensions": ["md"], "mime": "text/x-acme-md", "kind": "document", "description": "Acme Markdown" },
            { "id": "blend", "extensions": ["blend"], "mime": "application/x-blender", "kind": "document", "description": "%blender%" }
        ] }
    }));
    let kernel = Kernel::builder(tokio::runtime::Handle::current())
        .native(TypesPlugin)
        .manifest(pack, Tier::Community)
        .start()
        .unwrap();
    let registry = kernel.registry();
    assert_eq!(registry.plugin("atomo.types").unwrap().error, None);
    assert_eq!(registry.plugin("acme.pack").unwrap().error, None);

    let out = kernel
        .call(
            CallContext::default(),
            "types.detect",
            json!({ "items": [{ "name": "a.md" }, { "name": "x.blend" }, { "name": "src", "isDir": true }] }),
        )
        .await
        .unwrap();
    assert_eq!(out[0]["mime"], "text/x-acme-md");
    assert_eq!(out[0]["extension"], "md");
    assert_eq!(out[1]["kind"], "document");
    assert_eq!(out[1]["description"], "%blender%");
    assert_eq!(
        out[2],
        json!({ "mime": "inode/directory", "kind": "folder", "group": "inode", "description": "Folder", "extension": null })
    );

    let defs = kernel
        .call(CallContext::default(), "types.definitions", Value::Null)
        .await
        .unwrap();
    let defs = defs.as_array().unwrap();
    // `blend` replaced the built-in definition with the same id, in place.
    assert_eq!(defs.iter().filter(|d| d["id"] == "blend").count(), 1);
    assert!(defs.iter().any(|d| d["id"] == "acme.md"));

    let types = kernel.service::<Types>().unwrap();
    assert_eq!(&*types.detect("b.MD", false).mime, "text/x-acme-md");
}

#[test]
fn invalid_contribution_invalidates_contributor() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let bad = leak(json!({
        "manifestVersion": 1, "id": "acme.bad", "version": "1.0.0", "displayName": "Bad",
        "description": "", "engines": { "atomo": "^0.1.0" },
        "contributes": { "atomo.types/definitions": [{ "id": "x", "mime": "nope", "kind": "image", "description": "" }] }
    }));
    let kernel = Kernel::builder(rt.handle().clone())
        .native(TypesPlugin)
        .manifest(bad, Tier::Community)
        .start()
        .unwrap();
    assert!(kernel
        .registry()
        .plugin("acme.bad")
        .unwrap()
        .error
        .is_some());
    assert_eq!(kernel.registry().plugin("atomo.types").unwrap().error, None);
}
