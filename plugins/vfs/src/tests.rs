use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::*;

/// Lists hostile names, has no capabilities, counts watch calls.
#[derive(Default)]
struct Evil {
    watches: Arc<AtomicUsize>,
}

struct Guard(Arc<AtomicUsize>);
impl Drop for Guard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Provider for Evil {
    fn scheme(&self) -> &'static str {
        "evil"
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities::WATCH
    }
    fn list(&self, _uri: &Url, tx: BatchSender, _cancel: CancellationToken) {
        tokio::spawn(async move {
            let entries = ["ok", "../../etc/passwd", "..", "a\0b", "x\\y"]
                .into_iter()
                .map(|n| Entry::file(n, 1))
                .collect();
            let _ = tx
                .send(Ok(Batch {
                    entries,
                    done: true,
                }))
                .await;
        });
    }
    fn stat<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Entry>> {
        Box::pin(async move { Ok(Entry::file(uri::file_name(uri).unwrap_or_default(), 1)) })
    }
    fn watch(&self, _dir: &Url, sink: ChangeSink) -> VfsResult<WatchGuard> {
        self.watches.fetch_add(1, Ordering::SeqCst);
        sink.changed("../escape", ChangeKind::Created);
        sink.changed("fine", ChangeKind::Created);
        Ok(Box::new(Guard(self.watches.clone())))
    }
}

#[tokio::test]
async fn router_validates_names() {
    let vfs = Vfs::new();
    vfs.register(Arc::new(Evil::default()));
    let all = vfs.list_all("evil:///x").await.unwrap();
    assert_eq!(all.iter().map(|e| &*e.name).collect::<Vec<_>>(), ["ok"]);
    assert!(matches!(
        vfs.list("nope:/x", CancellationToken::new()),
        Err(VfsError::NoProvider(_))
    ));
}

#[tokio::test]
async fn router_checks_capabilities() {
    let vfs = Vfs::new();
    vfs.register(Arc::new(Evil::default()));
    let cancel = CancellationToken::new();
    assert_eq!(
        vfs.create_dir("evil:///d").await.unwrap_err().code(),
        "unsupported"
    );
    assert_eq!(
        vfs.delete("evil:///d", true, &cancel)
            .await
            .unwrap_err()
            .code(),
        "unsupported"
    );
    assert_eq!(
        vfs.trash("evil:///d").await.unwrap_err().code(),
        "unsupported"
    );
    assert_eq!(
        vfs.rename("evil:///a", "evil:///b", false)
            .await
            .unwrap_err()
            .code(),
        "unsupported"
    );
    assert_eq!(
        vfs.rename("evil:///a", "other:///b", false)
            .await
            .unwrap_err()
            .code(),
        "unsupported"
    );
    assert_eq!(
        vfs.copy("evil:///a", "evil:///b", CopyOptions::default(), &cancel)
            .await
            .unwrap_err()
            .code(),
        "unsupported"
    );
    assert_eq!(
        vfs.open_reader("evil:///a").await.err().unwrap().code(),
        "unsupported"
    );
    assert_eq!(vfs.stat("evil:///a/./b/").await.unwrap().name.as_ref(), "b");
    assert_eq!(vfs.stat("::").await.unwrap_err().code(), "invalidUri");
}

#[tokio::test]
async fn watches_are_refcounted_and_sinks_validate_names() {
    let evil = Evil::default();
    let count = evil.watches.clone();
    let vfs = Vfs::new();
    vfs.register(Arc::new(evil));
    let mut rx = vfs.changes();
    let a = vfs.watch("evil:///dir/").unwrap();
    let b = vfs.watch("evil:///dir").unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert_eq!(vfs.watched_dirs(), 1);
    let c = rx.recv().await.unwrap();
    assert_eq!(
        c.name.as_deref(),
        Some("fine"),
        "the hostile name was dropped"
    );
    assert_eq!(c.dir.as_str(), "evil:///dir");
    assert_eq!(&*c.key, a.key().as_ref());
    drop(a);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    drop(b);
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert_eq!(vfs.watched_dirs(), 0);
}

#[tokio::test]
async fn published_changes_carry_parent_and_name() {
    let vfs = Vfs::new();
    let mut rx = vfs.changes();
    vfs.publish_change("mem:///a/b%20c", ChangeKind::Modified)
        .unwrap();
    let c = rx.recv().await.unwrap();
    assert_eq!(
        (c.dir.as_str(), c.name.as_deref(), c.kind),
        ("mem:///a", Some("b c"), ChangeKind::Modified)
    );
    assert!(vfs.same("mem:///a/", "mem:/a"));
    assert!(
        !vfs.same("mem:///a", "mem:///A"),
        "unknown providers are case-sensitive"
    );
}
