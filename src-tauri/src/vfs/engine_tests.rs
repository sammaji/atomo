//! Engine suite (§10.3): routing, cross-provider copy, cancellation,
//! per-source partial failure, and progress reporting.

use std::sync::{Arc, Mutex};

use uuid::Uuid;

use crate::events::EventBus;

use super::engine::VfsEngine;
use super::error::VfsError;
use super::local::LocalProvider;
use super::mem::MemProvider;
use super::ops::OpCtx;
use super::types::{CopyOpts, OpProgress, WriteOpts};
use super::uri::VfsUri;

fn engine() -> VfsEngine {
    VfsEngine::new(EventBus::new(Arc::new(|_batch| {})))
}

fn op_ctx(engine: &VfsEngine) -> (Uuid, OpCtx) {
    op_ctx_with_progress(engine, |_| {})
}

fn op_ctx_with_progress(
    engine: &VfsEngine,
    on_progress: impl Fn(OpProgress) + Send + Sync + 'static,
) -> (Uuid, OpCtx) {
    let id = Uuid::new_v4();
    let (ct, guard) = engine.ops.start(id);
    // Leak the guard for the test's duration; tests drop it explicitly where
    // registry cleanup is under test.
    std::mem::forget(guard);
    (id, OpCtx::new(id, ct, on_progress))
}

async fn build_nested_tree(engine: &VfsEngine, root: &VfsUri) {
    engine.mkdir(root).await.unwrap();
    let sub = root.join("sub").unwrap();
    engine.mkdir(&sub).await.unwrap();
    engine
        .write_bytes(
            &root.join("top.txt").unwrap(),
            b"top".to_vec(),
            WriteOpts::default(),
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap();
    engine
        .write_bytes(
            &sub.join("nested.txt").unwrap(),
            b"nested".to_vec(),
            WriteOpts::default(),
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap();
}

async fn assert_tree_copied(engine: &VfsEngine, dest_root: &VfsUri) {
    let top = engine
        .read_all(&dest_root.join("top.txt").unwrap(), 1024)
        .await
        .unwrap();
    assert_eq!(top, b"top");
    let nested = engine
        .read_all(
            &dest_root.join("sub").unwrap().join("nested.txt").unwrap(),
            1024,
        )
        .await
        .unwrap();
    assert_eq!(nested, b"nested");
}

#[tokio::test]
async fn cross_provider_copy_mem_to_file_and_back() {
    let engine = engine();
    engine.register_provider(Arc::new(MemProvider::new()));
    engine.register_provider(Arc::new(LocalProvider::new()));

    let mem_root = VfsUri::parse("mem://engine-test/src").unwrap();
    build_nested_tree(&engine, &mem_root).await;

    let tmp = tempfile::tempdir().unwrap();
    let canonical = tmp.path().canonicalize().unwrap();
    let file_dest_dir = VfsUri::from_local_path(&canonical).unwrap();

    let (_id, op) = op_ctx(&engine);
    let results = engine
        .copy(
            vec![mem_root.clone()],
            file_dest_dir.clone(),
            CopyOpts::default(),
            &op,
        )
        .await;
    assert!(results.iter().all(|r| r.ok), "{results:?}");

    let copied_root = file_dest_dir.join("src").unwrap();
    assert_tree_copied(&engine, &copied_root).await;

    // ...and back: file:// -> mem://
    let mem_dest_dir = VfsUri::parse("mem://engine-test/dest").unwrap();
    engine.mkdir(&mem_dest_dir).await.unwrap();
    let (_id2, op2) = op_ctx(&engine);
    let results = engine
        .copy(
            vec![copied_root.clone()],
            mem_dest_dir.clone(),
            CopyOpts::default(),
            &op2,
        )
        .await;
    assert!(results.iter().all(|r| r.ok), "{results:?}");
    assert_tree_copied(&engine, &mem_dest_dir.join("src").unwrap()).await;
}

#[tokio::test]
async fn move_deletes_source_only_on_success() {
    let engine = engine();
    engine.register_provider(Arc::new(MemProvider::new()));
    engine.register_provider(Arc::new(LocalProvider::new()));

    let source = VfsUri::parse("mem://engine-test/a.txt").unwrap();
    engine
        .write_bytes(
            &source,
            b"data".to_vec(),
            WriteOpts::default(),
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let canonical = tmp.path().canonicalize().unwrap();
    let dest_dir = VfsUri::from_local_path(&canonical).unwrap();
    // Pre-create a colliding file at the destination so the copy phase of the
    // cross-provider move fails with AlreadyExists (overwrite: false).
    engine
        .write_bytes(
            &dest_dir.join("a.txt").unwrap(),
            b"existing".to_vec(),
            WriteOpts::default(),
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap();

    let (_id, op) = op_ctx(&engine);
    let results = engine
        .move_(
            vec![source.clone()],
            dest_dir.clone(),
            CopyOpts { overwrite: false },
            &op,
        )
        .await;
    assert_eq!(results.len(), 1);
    assert!(!results[0].ok);
    assert!(matches!(results[0].error, Some(VfsError::AlreadyExists(_))));

    // Source must survive since the copy (and thus the delete) never succeeded.
    assert!(engine.stat(&source).await.is_ok());
}

#[tokio::test]
async fn copy_into_self_is_rejected() {
    let engine = engine();
    engine.register_provider(Arc::new(MemProvider::new()));

    let source = VfsUri::parse("mem://engine-test/dir1").unwrap();
    engine.mkdir(&source).await.unwrap();

    let (_id, op) = op_ctx(&engine);
    let results = engine
        .copy(
            vec![source.clone()],
            source.clone(),
            CopyOpts::default(),
            &op,
        )
        .await;
    assert_eq!(results.len(), 1);
    assert!(!results[0].ok);
    assert!(matches!(results[0].error, Some(VfsError::InvalidTarget(_))));
}

#[tokio::test]
async fn per_source_partial_failure() {
    let engine = engine();
    engine.register_provider(Arc::new(MemProvider::new()));

    let dest_dir = VfsUri::parse("mem://engine-test/dest").unwrap();
    engine.mkdir(&dest_dir).await.unwrap();

    let source_ok = VfsUri::parse("mem://engine-test/ok.txt").unwrap();
    engine
        .write_bytes(
            &source_ok,
            b"ok".to_vec(),
            WriteOpts::default(),
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap();
    let source_collide = VfsUri::parse("mem://engine-test/collide.txt").unwrap();
    engine
        .write_bytes(
            &source_collide,
            b"new".to_vec(),
            WriteOpts::default(),
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap();
    engine
        .write_bytes(
            &dest_dir.join("collide.txt").unwrap(),
            b"old".to_vec(),
            WriteOpts::default(),
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap();

    let (_id, op) = op_ctx(&engine);
    let mut results = engine
        .copy(
            vec![source_ok.clone(), source_collide.clone()],
            dest_dir.clone(),
            CopyOpts { overwrite: false },
            &op,
        )
        .await;
    results.sort_by_key(|r| r.source.to_string());

    let ok_result = results.iter().find(|r| r.source == source_ok).unwrap();
    assert!(ok_result.ok, "{ok_result:?}");
    let collide_result = results.iter().find(|r| r.source == source_collide).unwrap();
    assert!(!collide_result.ok);
    assert!(matches!(
        collide_result.error,
        Some(VfsError::AlreadyExists(_))
    ));
}

#[tokio::test]
async fn cancellation_mid_copy_stops_and_cleans_up_registry() {
    let engine = engine();
    engine.register_provider(Arc::new(MemProvider::new()));
    engine.register_provider(Arc::new(LocalProvider::new()));

    // Cross-provider (mem -> file) so the engine takes its generic per-entry
    // streaming path instead of a provider's single-shot `copy_within` fast
    // path, which wouldn't give per-entry cancellation a chance to run.
    let src_dir = VfsUri::parse("mem://engine-test/src").unwrap();
    engine.mkdir(&src_dir).await.unwrap();
    // Each file exceeds the op-progress throttle's 64KiB threshold, so the
    // very first file's report() call fires immediately rather than being
    // throttled away.
    let big = vec![7u8; 70_000];
    for name in ["a.bin", "b.bin", "c.bin"] {
        engine
            .write_bytes(
                &src_dir.join(name).unwrap(),
                big.clone(),
                WriteOpts::default(),
                tokio_util::sync::CancellationToken::new(),
            )
            .await
            .unwrap();
    }

    let tmp = tempfile::tempdir().unwrap();
    let canonical = tmp.path().canonicalize().unwrap();
    let dest_dir = VfsUri::from_local_path(&canonical).unwrap();

    let id = Uuid::new_v4();
    let (ct, guard) = engine.ops.start(id);
    let cancelled_once = Arc::new(Mutex::new(false));
    let ct_for_progress = ct.clone();
    let cancelled_once_for_progress = cancelled_once.clone();
    let op = OpCtx::new(id, ct.clone(), move |_progress| {
        let mut done = cancelled_once_for_progress.lock().unwrap();
        if !*done {
            *done = true;
            ct_for_progress.cancel();
        }
    });

    let results = engine
        .copy(
            vec![src_dir.clone()],
            dest_dir.clone(),
            CopyOpts::default(),
            &op,
        )
        .await;
    assert!(
        results
            .iter()
            .any(|r| matches!(r.error, Some(VfsError::Cancelled))),
        "{results:?}"
    );

    assert!(engine.ops.contains(id));
    drop(guard);
    assert!(!engine.ops.contains(id));
}

#[tokio::test]
async fn progress_is_monotonic_and_finishes_at_total() {
    let engine = engine();
    engine.register_provider(Arc::new(MemProvider::new()));

    let src_dir = VfsUri::parse("mem://engine-test/src").unwrap();
    engine.mkdir(&src_dir).await.unwrap();
    for i in 0..5 {
        engine
            .write_bytes(
                &src_dir.join(&format!("f{i}.bin")).unwrap(),
                vec![1u8; 1000],
                WriteOpts::default(),
                tokio_util::sync::CancellationToken::new(),
            )
            .await
            .unwrap();
    }
    let dest_dir = VfsUri::parse("mem://engine-test/dest").unwrap();
    engine.mkdir(&dest_dir).await.unwrap();

    let progress_log: Arc<Mutex<Vec<OpProgress>>> = Arc::new(Mutex::new(Vec::new()));
    let log_for_progress = progress_log.clone();
    let (_id, op) =
        op_ctx_with_progress(&engine, move |p| log_for_progress.lock().unwrap().push(p));

    let results = engine
        .copy(vec![src_dir], dest_dir, CopyOpts::default(), &op)
        .await;
    assert!(results.iter().all(|r| r.ok), "{results:?}");

    let log = progress_log.lock().unwrap();
    assert!(!log.is_empty());
    let mut last_bytes = 0u64;
    let mut last_files = 0u64;
    for p in log.iter() {
        assert!(p.done_bytes >= last_bytes);
        assert!(p.done_files >= last_files);
        last_bytes = p.done_bytes;
        last_files = p.done_files;
    }
    let final_progress = log.last().unwrap();
    assert_eq!(final_progress.done_bytes, final_progress.total_bytes);
    assert_eq!(final_progress.done_files, final_progress.total_files);
}

#[tokio::test]
async fn cancel_op_marks_unknown_op_as_silent_no_op() {
    let engine = engine();
    // Cancelling an id that was never started must not panic.
    engine.ops.cancel(Uuid::new_v4());
}
