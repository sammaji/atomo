//! Change notifications: router events, native watches and watch reference
//! counting.

use std::time::Duration;

use tokio::sync::broadcast;

use super::{child, put, CaseResult, Fixture, Options};
use crate::{ChangeKind, VfsChange};

async fn expect_change(
    rx: &mut broadcast::Receiver<VfsChange>,
    key: &str,
    name: &str,
    within: Duration,
) -> CaseResult {
    let found = tokio::time::timeout(within, async {
        loop {
            match rx.recv().await {
                Ok(c)
                    if &*c.key == key
                        && (c.name.as_deref() == Some(name) || c.kind == ChangeKind::Rescan) =>
                {
                    return true
                }
                Ok(_) => {}
                Err(broadcast::error::RecvError::Lagged(_)) => return true,
                Err(_) => return false,
            }
        }
    })
    .await;
    ensure!(
        found == Ok(true),
        "no change for {name:?} within {within:?}"
    );
    Ok(())
}

pub(super) async fn router_change_events(fx: &Fixture, _: &Options) -> CaseResult {
    let key = fx.vfs.key(&fx.root).map_err(|e| e.to_string())?;
    let mut rx = fx.vfs.changes();
    let f = put(fx, "new.txt", b"x").await?;
    expect_change(&mut rx, &key, "new.txt", Duration::from_secs(2)).await?;
    fx.vfs
        .rename(&f, child(fx, "renamed.txt"), false)
        .await
        .ok();
    expect_change(&mut rx, &key, "renamed.txt", Duration::from_secs(2)).await?;
    let d = child(fx, "d");
    fx.vfs.create_dir(&d).await.map_err(|e| e.to_string())?;
    expect_change(&mut rx, &key, "d", Duration::from_secs(2)).await?;
    Ok(())
}

pub(super) async fn native_watch(fx: &Fixture, _: &Options) -> CaseResult {
    let touch = fx.touch.as_ref().unwrap();
    let token = fx.vfs.watch(&fx.root).map_err(|e| format!("watch: {e}"))?;
    let mut rx = fx.vfs.changes();
    // Some backends (FSEvents) need a moment before the stream is live.
    tokio::time::sleep(Duration::from_millis(300)).await;
    touch("external.txt");
    expect_change(
        &mut rx,
        token.key(),
        "external.txt",
        Duration::from_secs(10),
    )
    .await?;
    // Nested changes are not reported for the parent (watches are not recursive).
    drop(token);
    ensure!(fx.vfs.watched_dirs() == 0, "the watch outlived its token");
    Ok(())
}

pub(super) async fn watch_refcount(fx: &Fixture, _: &Options) -> CaseResult {
    let before = fx.vfs.watched_dirs();
    let a = fx.vfs.watch(&fx.root).map_err(|e| format!("watch: {e}"))?;
    let b = fx
        .vfs
        .watch(format!("{}/", fx.root))
        .map_err(|e| format!("watch: {e}"))?;
    ensure!(
        fx.vfs.watched_dirs() == before + 1,
        "two watches of one dir registered twice"
    );
    drop(a);
    ensure!(
        fx.vfs.watched_dirs() == before + 1,
        "first drop released a shared watch"
    );
    drop(b);
    ensure!(
        fx.vfs.watched_dirs() == before,
        "last drop did not release the watch"
    );
    Ok(())
}
