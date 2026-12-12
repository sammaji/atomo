use std::time::Duration;

use atomo_vfs::conformance::{self, Fixture, Options};
use atomo_vfs::{uri, EntryKind};

use super::*;

mod api;
mod confined;
#[cfg(unix)]
mod usage;

fn vfs() -> Arc<Vfs> {
    let vfs = Arc::new(Vfs::new());
    vfs.register(Arc::new(LocalProvider::new()));
    vfs
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_owned();
    Fixture {
        vfs: vfs(),
        root: uri::canonicalize(Url::from_directory_path(&path).unwrap().as_str()).unwrap(),
        touch: Some(Box::new(move |name| {
            fs::write(path.join(name), b"touched").unwrap()
        })),
        guard: Some(Box::new(dir)),
    }
}

/// The trash case uses the real OS trash (items are restored right away). It
/// runs on macOS, elsewhere only with `ATOMO_TEST_TRASH=1` (CI desktops may
/// have no usable trash for the temp directory).
#[tokio::test(flavor = "multi_thread")]
async fn conformance() {
    let options = Options {
        trash: cfg!(target_os = "macos") || std::env::var_os("ATOMO_TEST_TRASH").is_some(),
        ..Options::default()
    };
    let report = conformance::run(fixture, options).await;
    eprintln!("passed: {:?}\nskipped: {:?}", report.passed, report.skipped);
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_a_directory_in_batches() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::create_dir_all(dir.join("sub")).unwrap();
    for i in 0..600 {
        fs::write(dir.join(format!("f{i}.txt")), b"hello").unwrap();
    }
    fs::write(dir.join(".dot"), b"").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.join("sub"), dir.join("link")).unwrap();

    let vfs = vfs();
    let uri = Url::from_directory_path(dir).unwrap();
    let mut rx = vfs.list(uri.as_str(), CancellationToken::new()).unwrap();
    let mut all = Vec::new();
    let mut batches = 0;
    while let Some(batch) = rx.recv().await {
        let batch = batch.unwrap();
        batches += 1;
        all.extend(batch.entries);
        if batch.done {
            break;
        }
    }

    assert_eq!(all.len(), if cfg!(unix) { 603 } else { 602 });
    assert!(
        batches >= 2,
        "first batch is small, so 602 entries need several"
    );
    let sub = all.iter().find(|e| &*e.name == "sub").unwrap();
    assert_eq!(sub.kind, EntryKind::Directory);
    let f = all.iter().find(|e| &*e.name == "f1.txt").unwrap();
    assert_eq!((f.kind, f.size, f.hidden), (EntryKind::File, 5, false));
    assert!(f.modified_ms > 0 && f.version != 0);
    assert!(all.iter().find(|e| &*e.name == ".dot").unwrap().hidden);
    #[cfg(unix)]
    {
        let link = all.iter().find(|e| &*e.name == "link").unwrap();
        assert_eq!(link.kind, EntryKind::Symlink);
        assert!(link.link_to_dir && link.is_navigable());
        let target = vfs
            .read_link(uri::join(&uri::canonicalize(uri.as_str()).unwrap(), "link").unwrap())
            .await;
        assert_eq!(target.unwrap(), dir.join("sub").to_string_lossy());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_directory_is_an_error() {
    let mut rx = vfs()
        .list(
            "file:///definitely/not/here/atomo",
            CancellationToken::new(),
        )
        .unwrap();
    assert_eq!(rx.recv().await.unwrap().unwrap_err().code(), "not_found");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn overwrite_keeps_permissions_and_disk_usage_works() {
    use std::os::unix::fs::PermissionsExt;

    use atomo_vfs::WriteOptions;
    let tmp = tempfile::tempdir().unwrap();
    let script = tmp.path().join("run.sh");
    fs::write(&script, b"#!/bin/sh").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let vfs = vfs();
    let u = Url::from_file_path(&script).unwrap();
    let e = vfs
        .write(&u, b"#!/bin/sh\necho".to_vec(), WriteOptions::overwrite())
        .await
        .unwrap();
    assert!(e.executable);
    assert_eq!(
        fs::metadata(&script).unwrap().permissions().mode() & 0o777,
        0o755
    );
    let usage = vfs.disk_usage(&u).await.unwrap();
    assert!(usage.total > 0 && usage.available <= usage.total);
}

#[tokio::test(flavor = "multi_thread")]
async fn watch_reports_external_create_delete_and_rename() {
    let tmp = tempfile::tempdir().unwrap();
    let vfs = vfs();
    let dir = Url::from_directory_path(tmp.path()).unwrap();
    let token = vfs.watch(&dir).unwrap();
    let mut rx = vfs.changes();
    tokio::time::sleep(Duration::from_millis(300)).await;
    fs::write(tmp.path().join("a"), b"1").unwrap();
    fs::rename(tmp.path().join("a"), tmp.path().join("b")).unwrap();
    fs::create_dir(tmp.path().join("sub")).unwrap();
    fs::write(tmp.path().join("sub").join("deep"), b"1").unwrap();
    let mut names = std::collections::BTreeSet::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !(names.contains("a") && names.contains("b") && names.contains("sub")) {
        let c = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("watch events")
            .unwrap();
        assert_eq!(
            &*c.key,
            token.key().as_ref(),
            "only the watched directory reports"
        );
        if let Some(n) = c.name {
            names.insert(n.to_string());
        }
    }
    assert!(!names.contains("deep"), "watching is not recursive");
}
