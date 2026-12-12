//! `vfs.read` / `vfs.write` as a plugin calls them: text and base64,
//! optimistic concurrency, size caps and typed errors.

use atomo_kernel::{CallContext, Caller, KernelError};
use serde_json::{json, Value};

use super::confined::{url, World};
use crate::*;

async fn call(w: &World, method: &str, params: Value) -> Result<Value, KernelError> {
    let ctx = CallContext {
        sink: None,
        caller: Caller::Plugin("acme.reader".into()),
    };
    w.kernel.call(ctx, method, params).await
}

fn code(r: Result<Value, KernelError>) -> String {
    r.map(|v| format!("ok: {v}"))
        .unwrap_or_else(|e| e.code.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn edits_a_text_file_with_optimistic_concurrency() {
    let w = World::new();
    w.grant("fs.read", &w.root);
    w.grant("fs.write", &w.root);
    let note = url(&w.root.join("note.md"));
    fs::write(w.root.join("note.md"), "# Hello\n").unwrap();

    let read = call(&w, "vfs.read", json!({ "uri": note, "encoding": "utf8" }))
        .await
        .unwrap();
    assert_eq!(read["text"], "# Hello\n");
    assert_eq!(read["eof"], true);
    let v1 = read["version"].as_str().unwrap().to_owned();

    let saved = call(
        &w,
        "vfs.write",
        json!({ "uri": note, "text": "# Hello, world\n", "expectVersion": v1 }),
    )
    .await
    .unwrap();
    assert_ne!(saved["version"], v1.as_str());
    assert_eq!(
        fs::read_to_string(w.root.join("note.md")).unwrap(),
        "# Hello, world\n"
    );
    // A stale version is a conflict, and nothing is written.
    let stale = json!({ "uri": note, "text": "lost", "expectVersion": v1 });
    assert_eq!(code(call(&w, "vfs.write", stale).await), "conflict");
    assert_eq!(
        fs::read_to_string(w.root.join("note.md")).unwrap(),
        "# Hello, world\n"
    );
    // No temp files are left behind.
    let names: Vec<String> = fs::read_dir(&w.root)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");

    // Creating, and expecting a file that is not there.
    let new = url(&w.root.join("new.md"));
    let gone = json!({ "uri": new, "text": "x", "expectVersion": v1 });
    assert_eq!(code(call(&w, "vfs.write", gone).await), "conflict");
    call(&w, "vfs.write", json!({ "uri": new, "text": "x" }))
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(w.root.join("new.md")).unwrap(), "x");
}

#[tokio::test(flavor = "multi_thread")]
async fn binary_content_travels_as_base64() {
    let w = World::new();
    w.grant("fs.read", &w.root);
    w.grant("fs.write", &w.root);
    let bin = url(&w.root.join("blob.bin"));
    // [0, 159, 146, 150, 255]
    call(&w, "vfs.write", json!({ "uri": bin, "base64": "AJ+Slv8=" }))
        .await
        .unwrap();
    assert_eq!(
        fs::read(w.root.join("blob.bin")).unwrap(),
        [0, 159, 146, 150, 255]
    );
    let read = call(&w, "vfs.read", json!({ "uri": bin })).await.unwrap();
    assert_eq!(read["data"], "AJ+Slv8=");
    let text = json!({ "uri": bin, "encoding": "utf8" });
    assert_eq!(code(call(&w, "vfs.read", text).await), "invalidEncoding");
}

#[tokio::test(flavor = "multi_thread")]
async fn writes_need_write_access_and_respect_the_caps() {
    let w = World::new();
    w.grant("fs.read", &w.root);
    let note = url(&w.root.join("sub/inside.txt"));
    let write = json!({ "uri": note, "text": "changed" });
    assert_eq!(code(call(&w, "vfs.write", write).await), "permissionDenied");
    let outside = json!({ "uri": url(&w.outside.join("secret.txt")), "encoding": "utf8" });
    assert_eq!(
        code(call(&w, "vfs.read", outside).await),
        "permissionDenied"
    );

    w.grant("fs.write", &w.root);
    let both = json!({ "uri": note, "text": "a", "base64": "YQ==" });
    assert_eq!(code(call(&w, "vfs.write", both).await), "invalid_params");
    let huge = json!({ "uri": note, "text": "x".repeat(16 << 20 | 1) });
    assert_eq!(code(call(&w, "vfs.write", huge).await), "tooLarge");
    let dir = json!({ "uri": url(&w.root.join("sub")), "text": "x" });
    assert_eq!(code(call(&w, "vfs.write", dir).await), "isADirectory");
    assert_eq!(
        fs::read_to_string(w.root.join("sub/inside.txt")).unwrap(),
        "inside"
    );
}

/// A frontend command declaring `location:read`, run from a menu while the
/// pane shows `granted/`: the plugin reads that folder, recursively, and
/// nothing else; a tab opened on it keeps it after the command.
#[tokio::test(flavor = "multi_thread")]
async fn location_intents_grant_exactly_the_pane_location() {
    let tmp = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(tmp.path()).unwrap();
    fs::create_dir_all(base.join("here/deep")).unwrap();
    fs::create_dir_all(base.join("there")).unwrap();
    fs::write(base.join("here/deep/a.txt"), "a").unwrap();
    fs::write(base.join("there/b.txt"), "b").unwrap();
    let manifest = json!({
        "manifestVersion": 1, "id": "acme.reader", "version": "1.0.0", "displayName": "Reader",
        "description": "", "engines": { "atomo": "^0.1.0" }, "frontend": { "runtime": "sandbox" },
        "contributes": { "commands": [
            { "id": "acme.reader.open", "title": "Open", "access": ["location:read"] }
        ] }
    })
    .to_string();
    let kernel = atomo_kernel::Kernel::builder(tokio::runtime::Handle::current())
        .native(atomo_vfs::VfsPlugin)
        .native(FsLocalPlugin)
        .manifest(
            Box::leak(manifest.into_boxed_str()),
            atomo_kernel::Tier::Dev,
        )
        .start()
        .unwrap();
    let shell = CallContext::default();
    let plugin = CallContext {
        sink: None,
        caller: Caller::Plugin("acme.reader".into()),
    };
    let read = |p: &std::path::Path| json!({ "uri": url(p), "encoding": "utf8" });
    let here = url(&base.join("here"));
    let begin = json!({ "command": "acme.reader.open", "source": "menu", "resources": [here] });
    let inv = kernel
        .call(shell.clone(), "broker.beginInvocation", begin)
        .await
        .unwrap();
    let deep = kernel
        .call(
            plugin.clone(),
            "vfs.read",
            read(&base.join("here/deep/a.txt")),
        )
        .await
        .unwrap();
    assert_eq!(deep["text"], "a");
    let there = kernel
        .call(plugin.clone(), "vfs.read", read(&base.join("there/b.txt")))
        .await;
    assert_eq!(code(there), "permissionDenied");
    let write = json!({ "uri": url(&base.join("here/new.txt")), "text": "x" });
    assert_eq!(
        code(kernel.call(plugin.clone(), "vfs.write", write).await),
        "permissionDenied"
    );

    let open = json!({ "plugin": "acme.reader", "uri": here, "access": "read" });
    let tab = kernel
        .call(shell.clone(), "broker.openResource", open)
        .await
        .unwrap();
    kernel
        .call(
            shell.clone(),
            "broker.endInvocation",
            json!({ "invocationId": inv["invocationId"] }),
        )
        .await
        .unwrap();
    let still = kernel
        .call(
            plugin.clone(),
            "vfs.read",
            read(&base.join("here/deep/a.txt")),
        )
        .await;
    assert!(still.is_ok());
    kernel
        .call(
            shell,
            "broker.closeResource",
            json!({ "grantId": tab["grantId"] }),
        )
        .await
        .unwrap();
    let after = kernel
        .call(plugin, "vfs.read", read(&base.join("here/deep/a.txt")))
        .await;
    assert_eq!(code(after), "permissionDenied");
}
