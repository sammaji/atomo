//! Listings: paging of large directories and cancellation.

use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::{child, CaseResult, Fixture, Options};
use crate::{WriteOptions, BATCH_SIZE};

pub(super) async fn large_directory_paging(fx: &Fixture, o: &Options) -> CaseResult {
    let n = o.large_dir;
    let mut set = tokio::task::JoinSet::new();
    for i in 0..n {
        let (vfs, u) = (fx.vfs.clone(), child(fx, &format!("file {i:05}.txt")));
        set.spawn(async move { vfs.write(&u, vec![], WriteOptions::create_new()).await });
        if set.len() >= 32 {
            set.join_next()
                .await
                .unwrap()
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
        }
    }
    while let Some(r) = set.join_next().await {
        r.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    }
    let mut rx = fx
        .vfs
        .list(&fx.root, CancellationToken::new())
        .map_err(|e| e.to_string())?;
    let (mut batches, mut seen) = (0, std::collections::HashSet::new());
    while let Some(b) = rx.recv().await {
        let b = b.map_err(|e| e.to_string())?;
        batches += 1;
        for e in b.entries {
            ensure!(seen.insert(e.name.clone()), "duplicate {:?}", e.name);
        }
        if b.done {
            break;
        }
    }
    ensure!(seen.len() == n, "listed {} of {n}", seen.len());
    ensure!(
        n <= BATCH_SIZE || batches > 1,
        "{n} entries came in a single batch (not paged)"
    );
    Ok(())
}

pub(super) async fn list_cancellation(fx: &Fixture, _: &Options) -> CaseResult {
    for i in 0..300 {
        fx.vfs
            .write(
                child(fx, &format!("f{i}")),
                vec![],
                WriteOptions::create_new(),
            )
            .await
            .map_err(|e| e.to_string())?;
    }
    let cancel = CancellationToken::new();
    let mut rx = fx
        .vfs
        .list(&fx.root, cancel.clone())
        .map_err(|e| e.to_string())?;
    let first = rx.recv().await;
    ensure!(matches!(first, Some(Ok(_))), "no first batch");
    cancel.cancel();
    let drained = tokio::time::timeout(Duration::from_secs(5), async {
        let mut n = 0;
        while rx.recv().await.is_some() {
            n += 1;
        }
        n
    })
    .await;
    ensure!(drained.is_ok(), "the stream did not end after cancellation");
    // Cancelling before anything arrives ends the stream too.
    let cancel = CancellationToken::new();
    cancel.cancel();
    let mut rx = fx.vfs.list(&fx.root, cancel).map_err(|e| e.to_string())?;
    let ended = tokio::time::timeout(Duration::from_secs(5), async {
        while rx.recv().await.is_some() {}
    })
    .await;
    ensure!(ended.is_ok(), "a pre-cancelled listing did not end");
    Ok(())
}
