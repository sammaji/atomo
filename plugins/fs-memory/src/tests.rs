use std::sync::Arc;
use std::time::Duration;

use atomo_vfs::conformance::{self, Fixture, Options};
use atomo_vfs::{ChangeKind, Vfs, VfsError, WriteOptions};

use super::*;

fn fixture() -> Fixture {
    let mem = MemFs::new();
    let vfs = Arc::new(Vfs::new());
    vfs.register(Arc::new(mem.clone()));
    let root = mem.seed_dir("/fixture root");
    let toucher = mem.clone();
    Fixture {
        vfs,
        root,
        touch: Some(Box::new(move |name| {
            toucher.seed_file(&format!("/fixture root/{name}"), b"touched".to_vec());
        })),
        guard: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn conformance() {
    let report = conformance::run(fixture, Options::default()).await;
    assert!(
        report.skipped.is_empty(),
        "mem:// has every capability: {:?}",
        report.skipped
    );
    assert_eq!(report.passed.len(), 21);
}

#[tokio::test]
async fn seeding_and_assertions() {
    let mem = MemFs::new();
    let u = mem.seed_file("/a/b/c.txt", "hello");
    assert_eq!(u.as_str(), "mem:///a/b/c.txt");
    assert_eq!(mem.children("/a"), ["b"]);
    assert_eq!(mem.read_file("/a/b/c.txt").unwrap(), b"hello");
    assert_eq!(mem.uri("a b").as_str(), "mem:///a%20b");
    let vfs = Vfs::new();
    vfs.register(Arc::new(mem.clone()));
    assert_eq!(vfs.read_to_end(&u, 100).await.unwrap(), b"hello");
    mem.seed_symlink("/a/link", "b/c.txt");
    assert_eq!(vfs.read_link(mem.uri("/a/link")).await.unwrap(), "b/c.txt");
    let usage = vfs.disk_usage(&u).await.unwrap();
    assert_eq!(usage.total - usage.available, 5);
}

#[tokio::test]
async fn faults_and_readonly() {
    let mem = MemFs::new();
    let vfs = Vfs::new();
    vfs.register(Arc::new(mem.clone()));
    let u = mem.seed_file("/f", "x");
    mem.fail_next("/f", VfsError::Busy("locked".into()));
    assert_eq!(vfs.stat(&u).await.unwrap_err().code(), "busy");
    assert!(vfs.stat(&u).await.is_ok(), "faults fire once");

    mem.set_readonly("/f", true);
    assert!(vfs.stat(&u).await.unwrap().readonly);
    let cancel = tokio_util::sync::CancellationToken::new();
    assert_eq!(
        vfs.delete(&u, false, &cancel).await.unwrap_err().code(),
        "permissionDenied"
    );
    assert_eq!(
        vfs.write(&u, b"y".to_vec(), WriteOptions::overwrite())
            .await
            .unwrap_err()
            .code(),
        "permissionDenied"
    );
    mem.seed_dir("/ro");
    mem.set_readonly("/ro", true);
    assert_eq!(
        vfs.create_dir(mem.uri("/ro/x")).await.unwrap_err().code(),
        "permissionDenied"
    );
}

#[tokio::test]
async fn two_volumes_are_independent() {
    let (a, b) = (MemFs::new(), MemFs::with_scheme("mem2"));
    let vfs = Vfs::new();
    vfs.register(Arc::new(a.clone()));
    vfs.register(Arc::new(b.clone()));
    let f = a.seed_file("/f", "x");
    assert!(!b.exists("/f"));
    assert_eq!(
        vfs.rename(&f, b.uri("/f"), false).await.unwrap_err().code(),
        "unsupported"
    );
}

#[tokio::test]
async fn native_watch_reports_seeded_changes_and_stops() {
    let mem = MemFs::new();
    let vfs = Vfs::new();
    vfs.register(Arc::new(mem.clone()));
    let dir = mem.seed_dir("/w");
    let mut rx = vfs.changes();
    let token = vfs.watch(&dir).unwrap();
    assert_eq!(mem.watched(), 1);
    mem.seed_file("/w/x", "1");
    mem.seed_file("/w/sub/deep", "1"); // `sub` is reported, `deep` is not (not recursive)
    let mut got = vec![];
    while let Ok(Ok(c)) = tokio::time::timeout(Duration::from_millis(100), rx.recv()).await {
        got.push((c.name.unwrap().to_string(), c.kind));
    }
    assert_eq!(
        got,
        [
            ("x".to_owned(), ChangeKind::Created),
            ("sub".to_owned(), ChangeKind::Created)
        ]
    );
    drop(token);
    assert_eq!(mem.watched(), 0);
}

/// The plugin through a real kernel: protocol methods and `vfs.changed`.
#[tokio::test(flavor = "multi_thread")]
async fn plugin_methods_and_change_events() {
    use atomo_kernel::{CallContext, EventMessage, Kernel};
    use atomo_protocol::{ProviderInfo, UriSegment, VfsChangedEvent, VfsEntry};
    use serde_json::json;

    let kernel = Kernel::builder(tokio::runtime::Handle::current())
        .native(atomo_vfs::VfsPlugin)
        .native(FsMemoryPlugin)
        .start()
        .unwrap();
    let call = |m: &'static str, p: serde_json::Value| {
        let k = kernel.clone();
        async move { k.call(CallContext::default(), m, p).await }
    };

    let providers: Vec<ProviderInfo> =
        serde_json::from_value(call("vfs.providers", json!({})).await.unwrap()).unwrap();
    let mem = providers.iter().find(|p| p.scheme == "mem").unwrap();
    assert_eq!(
        (mem.label.as_str(), mem.available, mem.watch.as_str()),
        ("Memory", true, "native")
    );
    assert!(mem.capabilities.iter().any(|c| c == "trash"));
    assert_eq!(mem.plugin.as_deref(), Some("atomo.fs-memory"));

    let fs = kernel.service::<MemFs>().unwrap();
    fs.seed_file("/docs/a b.txt", "hello");
    let entry: VfsEntry = serde_json::from_value(
        call("vfs.stat", json!({"uri": "mem:///docs/./a%20b.txt"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        (entry.uri.as_str(), entry.name.as_str(), entry.size),
        ("mem:///docs/a%20b.txt", "a b.txt", 5.0)
    );
    assert_eq!(entry.version.len(), 16);
    let err = call("vfs.stat", json!({"uri": "mem:///nope"}))
        .await
        .unwrap_err();
    assert_eq!(err.code, "not_found");

    let crumbs: Vec<UriSegment> = serde_json::from_value(
        call("vfs.segments", json!({"uri": "mem:///docs/a%20b.txt"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        crumbs
            .iter()
            .map(|s| (s.label.as_str(), s.uri.as_str()))
            .collect::<Vec<_>>(),
        [
            ("Memory", "mem:///"),
            ("docs", "mem:///docs"),
            ("a b.txt", "mem:///docs/a%20b.txt")
        ]
    );
    let parent = call("vfs.parent", json!({"uri": "mem:///docs/"}))
        .await
        .unwrap();
    assert_eq!(parent, json!({"uri": "mem:///"}));
    let root_parent = call("vfs.parent", json!({"uri": "mem:///"})).await.unwrap();
    assert_eq!(root_parent, json!({"uri": null}));
    let canon = call("vfs.canonicalize", json!({"uri": "MEM:/docs//x/../"}))
        .await
        .unwrap();
    assert_eq!(canon, json!({"uri": "mem:///docs"}));

    // Mutations through the service are coalesced into one `vfs.changed`.
    let mut sub = kernel.events().subscribe(vec!["vfs.changed".into()]);
    let vfs = kernel.service::<Vfs>().unwrap();
    for i in 0..3 {
        vfs.write(
            format!("mem:///docs/n{i}"),
            vec![],
            WriteOptions::create_new(),
        )
        .await
        .unwrap();
    }
    vfs.create_dir("mem:///other").await.unwrap();
    let msg = tokio::time::timeout(Duration::from_secs(5), sub.recv())
        .await
        .unwrap()
        .unwrap();
    let EventMessage::Event { event } = msg else {
        panic!("{msg:?}")
    };
    assert_eq!(event.source, "atomo.vfs");
    let payload: VfsChangedEvent = serde_json::from_value(event.payload).unwrap();
    assert!(!payload.overflow);
    let docs = payload
        .changes
        .iter()
        .find(|c| c.uri == "mem:///docs")
        .unwrap();
    assert_eq!(docs.names, ["n0", "n1", "n2"]);
    assert_eq!(docs.kinds, [ChangeKind::Created]);
    assert!(payload
        .changes
        .iter()
        .any(|c| c.uri == "mem:///" && c.names == ["other"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn usage_walks_the_listings_of_providers_without_a_fast_path() {
    use atomo_vfs::usage::NoFilter;
    use atomo_vfs::UsageScan;
    use tokio_util::sync::CancellationToken;

    let mem = MemFs::new();
    mem.seed_file("/r/a/x.bin", vec![0u8; 300]);
    mem.seed_file("/r/a/deep/y.bin", vec![0u8; 200]);
    mem.seed_file("/r/z.txt", "hello");
    mem.seed_symlink("/r/loop", "/r");
    let vfs = Arc::new(Vfs::new());
    vfs.register(Arc::new(mem.clone()));
    let scan = UsageScan::new(1, Arc::new(NoFilter), CancellationToken::new());
    let progress = scan.progress.clone();
    let tree = vfs.usage(mem.uri("/r"), scan).await.unwrap();
    assert_eq!(
        tree.count, 4,
        "three files and the link, which is not followed"
    );
    assert_eq!(
        tree.size,
        505 + tree
            .children
            .iter()
            .find(|c| c.name == "loop")
            .unwrap()
            .size
    );
    let a = tree.children.iter().find(|c| c.name == "a").unwrap();
    assert_eq!((a.size, a.count), (500, 2));
    assert!(a.children.is_empty(), "deeper than the depth: totals only");
    assert_eq!(progress.errors(), 0);
    assert!(progress.scanned() >= 6);
}
