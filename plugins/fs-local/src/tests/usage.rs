//! Disk-usage scans: the handle walk never follows symlinks, skips
//! protected folders, counts hard links once and stays inside a confined
//! caller's grants.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use atomo_kernel::{CallContext, Caller, Principal};
use atomo_protocol::{DiskUsageResult, UsageNode};
use atomo_vfs::usage::NoFilter;
use atomo_vfs::{UsageScan, UsageTree, VfsError};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::confined::{symlink, url, World};
use crate::*;
use atomo_vfs::EntryKind;

fn bytes(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path).unwrap().blocks() * 512
}

fn child<'a>(node: &'a UsageNode, name: &str) -> Option<&'a UsageNode> {
    node.children.iter().find(|c| c.name == name)
}

fn find<'a>(tree: &'a UsageTree, name: &str) -> Option<&'a UsageTree> {
    tree.children.iter().find(|c| c.name == name)
}

/// `granted/` gets: a nested folder, a symlink loop, a link out of the
/// grant, a hard link and a protected `.netrc` folder.
fn populate(w: &World) {
    let r = &w.root;
    fs::create_dir_all(r.join("a/b")).unwrap();
    fs::write(r.join("a/one.bin"), vec![1u8; 10_000]).unwrap();
    fs::write(r.join("a/b/two.bin"), vec![2u8; 20_000]).unwrap();
    fs::hard_link(r.join("a/b/two.bin"), r.join("a/twin.bin")).unwrap();
    symlink(".", r.join("a/loop"));
    symlink("..", r.join("a/b/up"));
    symlink(&w.outside, r.join("out"));
    fs::create_dir_all(r.join(".netrc")).unwrap();
    fs::write(r.join(".netrc/hidden.bin"), vec![3u8; 50_000]).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn scans_without_following_links_or_entering_protected_folders() {
    let w = World::new();
    populate(&w);
    let user = w.vfs.scoped(w.kernel.broker(), Principal::User);
    let root = url(&w.root);
    let scan = user.usage_scan(
        &w.vfs.canonicalize(&root).unwrap(),
        6,
        CancellationToken::new(),
    );
    let progress = scan.progress.clone();
    let tree = user.usage(&root, scan).await.unwrap();

    let expected = bytes(&w.root.join("sub/inside.txt"))
        + bytes(&w.root.join("a/one.bin"))
        + bytes(&w.root.join("a/b/two.bin"))
        + bytes(&w.root.join("a/loop"))
        + bytes(&w.root.join("a/b/up"))
        + bytes(&w.root.join("out"));
    assert_eq!(tree.size, expected);
    assert!(
        find(&tree, ".netrc").is_none(),
        "protected folders are skipped"
    );
    let a = find(&tree, "a").unwrap();
    assert_eq!(find(a, "loop").unwrap().kind, EntryKind::Symlink);
    // inside.txt, one.bin, two.bin, twin.bin (counted, 0 bytes), 3 links.
    assert_eq!(tree.count, 7);
    assert_eq!(
        find(a, "twin.bin").map(|t| t.size).unwrap_or(0)
            + find(find(a, "b").unwrap(), "two.bin").unwrap().size,
        bytes(&w.root.join("a/b/two.bin"))
    );
    assert_eq!(progress.bytes(), expected);
    assert_eq!(progress.errors(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn depth_limits_the_nodes_not_the_totals() {
    let w = World::new();
    populate(&w);
    let user = w.vfs.scoped(w.kernel.broker(), Principal::User);
    let root = w.vfs.canonicalize(url(&w.root)).unwrap();
    let tree = user
        .usage(&root, user.usage_scan(&root, 1, CancellationToken::new()))
        .await
        .unwrap();
    let a = find(&tree, "a").unwrap();
    assert!(a.children.is_empty());
    assert!(a.size >= 30_000);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_confined_scan_stays_in_the_grant() {
    let w = World::new();
    populate(&w);
    w.grant("fs.read", &w.root);
    let s = w.scoped();
    let root = w.vfs.canonicalize(url(&w.root)).unwrap();
    let tree = s
        .usage(&root, s.usage_scan(&root, 6, CancellationToken::new()))
        .await
        .unwrap();
    assert_eq!(find(&tree, "out").unwrap().kind, EntryKind::Symlink);
    assert!(find(&tree, ".netrc").is_none());
    // Outside the grant: refused before anything is walked.
    let outside = w.vfs.canonicalize(url(&w.outside)).unwrap();
    let err = s
        .usage(
            &outside,
            s.usage_scan(&outside, 6, CancellationToken::new()),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, VfsError::PermissionDenied(_)), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_scan_stops() {
    let w = World::new();
    populate(&w);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let root = url(&w.root);
    let scan = UsageScan::new(6, Arc::new(NoFilter), cancel);
    let err = w.vfs.usage(&root, scan).await.unwrap_err();
    assert_eq!(err, VfsError::Cancelled);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_api_streams_progress_and_needs_a_grant() {
    let w = World::new();
    populate(&w);
    let seen = Arc::new(parking_lot::Mutex::new(Vec::<Value>::new()));
    let sink_seen = seen.clone();
    let call = CallContext {
        sink: Some(Arc::new(move |v| sink_seen.lock().push(v))),
        caller: Caller::Plugin("acme.reader".into()),
    };
    let params = json!({ "uri": url(&w.root), "minFraction": 0.0 });
    let err = w
        .kernel
        .call(call.clone(), "vfs.diskUsage", params.clone())
        .await
        .unwrap_err();
    assert_eq!(err.code, "permissionDenied");

    w.grant("fs.read", &w.root);
    let out = w.kernel.call(call, "vfs.diskUsage", params).await.unwrap();
    let result: DiskUsageResult = serde_json::from_value(out).unwrap();
    assert_eq!(result.root.uri, url(&w.root));
    assert!(child(&result.root, "a").is_some_and(|a| child(a, "b").is_some()));
    assert_eq!(result.errors, 0.0);
    assert!(seen.lock().iter().any(|v| v["type"] == "started"));
}

/// `cargo test -p atomo-fs-local --release -- --ignored usage_perf --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "creates 100k files"]
async fn usage_perf_100k_files() {
    let tmp = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(tmp.path()).unwrap();
    for d in 0..1000 {
        let dir = base.join(format!("d{}/e{}", d / 50, d));
        fs::create_dir_all(&dir).unwrap();
        for f in 0..100 {
            fs::File::create(dir.join(format!("f{f}"))).unwrap();
        }
    }
    let vfs = Arc::new(Vfs::new());
    vfs.register(Arc::new(LocalProvider::new()));
    let root = url(&base);
    let started = Instant::now();
    let scan = UsageScan::new(6, Arc::new(NoFilter), CancellationToken::new());
    let tree = vfs.usage(&root, scan).await.unwrap();
    let elapsed = started.elapsed();
    assert_eq!(tree.count, 100_000);
    eprintln!("scanned 100k files in {elapsed:?}");
}
