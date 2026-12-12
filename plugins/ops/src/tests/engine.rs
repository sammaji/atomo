//! The engine end to end: jobs, conflicts, undo/redo, safety rails, hooks,
//! failures, cancellation, crash detection, progress, concurrency.

use std::time::Duration;

use atomo_kernel::ErrorCode;
use atomo_vfs::VfsError;
use serde_json::json;

use super::*;
use crate::hooks::{FailMode, HookDecision, HookFuture, HookOrder, HookSpec, OpHook, PlanSummary};
use crate::model::{
    ConfirmationReason, ConflictKind, ConflictPolicy, ErrorDecision, ErrorPolicy, Resolutions,
};
use crate::{Origin, PROTECTED_HOOK_ID};

async fn run(e: &Env, r: OpRequest) -> Job {
    let id = e.ops.submit(r, Origin::user()).unwrap();
    completed(&e.ops, &id).await
}

async fn undo(e: &Env) -> Job {
    let id = e.ops.undo(Origin::user()).unwrap();
    completed(&e.ops, &id).await
}

async fn redo(e: &Env) -> Job {
    let id = e.ops.redo(Origin::user()).unwrap();
    completed(&e.ops, &id).await
}

#[tokio::test]
async fn copy_then_undo_then_redo() {
    let e = env();
    let f = e.mem.seed_file("/src/a.txt", "A");
    e.mem.seed_file("/src/d/x.txt", "X");
    let d = e.mem.uri("/src/d");
    let dst = e.mem.seed_dir("/dst");
    let job = run(&e, req(OpKind::Copy, &[&f, &d], Some(&dst))).await;
    assert_eq!(job.created, ["mem:///dst/a.txt", "mem:///dst/d"]);
    assert!(job.undoable);
    assert_eq!(text(&e.mem, "/dst/d/x.txt"), "X");
    assert_eq!((job.progress.items_done, job.progress.items_total), (3, 3));
    assert_eq!(
        e.ops.undo_stack().unwrap().undo[0].description,
        "Copy 2 items to dst"
    );

    // Undo trashes the copies (never deletes them).
    undo(&e).await;
    assert!(e.mem.children("/dst").is_empty());
    assert_eq!(e.mem.trash_len(), 2);
    assert!(e.mem.exists("/src/a.txt"));
    let stack = e.ops.undo_stack().unwrap();
    assert!(stack.undo.is_empty());
    assert_eq!(stack.redo[0].description, "Copy 2 items to dst");

    // Redo puts them back (from the trash).
    redo(&e).await;
    assert_eq!(text(&e.mem, "/dst/a.txt"), "A");
    assert_eq!(text(&e.mem, "/dst/d/x.txt"), "X");
    assert_eq!(e.ops.undo_stack().unwrap().undo.len(), 1);
    undo(&e).await;
    assert!(e.mem.children("/dst").is_empty());
}

#[tokio::test]
async fn move_rename_trash_create_round_trip_through_undo_and_redo() {
    let e = env();
    let f = e.mem.seed_file("/a/f.txt", "F");
    let dst = e.mem.seed_dir("/b");

    run(&e, req(OpKind::Move, &[&f], Some(&dst))).await;
    assert!(!e.mem.exists("/a/f.txt") && e.mem.exists("/b/f.txt"));
    undo(&e).await;
    assert!(e.mem.exists("/a/f.txt") && !e.mem.exists("/b/f.txt"));
    redo(&e).await;
    assert!(e.mem.exists("/b/f.txt"));
    undo(&e).await;

    let mut r = req(OpKind::Rename, &[&f], None);
    r.options.names = vec!["g.txt".into()];
    let job = run(&e, r).await;
    assert_eq!(job.description, "Rename “f.txt” to “g.txt”");
    assert_eq!(job.created, ["mem:///a/g.txt"]);
    undo(&e).await;
    assert!(e.mem.exists("/a/f.txt") && !e.mem.exists("/a/g.txt"));
    redo(&e).await;
    assert!(e.mem.exists("/a/g.txt"));

    let g = e.mem.uri("/a/g.txt");
    run(&e, req(OpKind::Trash, &[&g], None)).await;
    assert!(!e.mem.exists("/a/g.txt"));
    undo(&e).await;
    assert_eq!(text(&e.mem, "/a/g.txt"), "F");
    redo(&e).await;
    assert!(!e.mem.exists("/a/g.txt"));
    undo(&e).await;

    let a = e.mem.uri("/a");
    let job = run(&e, req(OpKind::CreateDir, &[], Some(&a))).await;
    assert_eq!(job.created, ["mem:///a/untitled%20folder"]);
    let mut r = req(OpKind::CreateFile, &[], Some(&a));
    r.options.names = vec!["n.md".into()];
    r.options.content = Some("hello".into());
    run(&e, r).await;
    assert_eq!(text(&e.mem, "/a/n.md"), "hello");
    undo(&e).await;
    undo(&e).await;
    assert_eq!(e.mem.children("/a"), ["g.txt"]);
    redo(&e).await;
    assert!(e.mem.exists("/a/untitled folder"));

    let stack = e.ops.undo_stack().unwrap();
    assert_eq!(stack.undo[0].description, "New Folder “untitled folder”");
    assert_eq!(stack.redo[0].description, "New File “n.md”");
    // A new operation clears the redo stack.
    run(&e, req(OpKind::CreateDir, &[], Some(&a))).await;
    assert!(e.ops.undo_stack().unwrap().redo.is_empty());
}

#[tokio::test]
async fn cross_provider_move_streams_verifies_and_removes_sources_after_copy() {
    let e = env();
    e.mem.seed_file("/src/d/one.txt", "1".repeat(3 << 20));
    e.mem.seed_file("/src/d/sub/two.txt", "22");
    let d = e.mem.uri("/src/d");
    let dst = e.mem2.seed_dir("/dst");
    let job = run(&e, req(OpKind::Move, &[&d], Some(&dst))).await;
    assert!(!e.mem.exists("/src/d"));
    assert_eq!(e.mem2.read_file("/dst/d/one.txt").unwrap().len(), 3 << 20);
    assert_eq!(text(&e.mem2, "/dst/d/sub/two.txt"), "22");
    assert_eq!(job.progress.bytes_done, (3 << 20) + 2);
    assert_eq!(job.created, ["mem2:///dst/d"]);

    // Undo streams everything back and removes the emptied folders.
    undo(&e).await;
    assert_eq!(e.mem.read_file("/src/d/one.txt").unwrap().len(), 3 << 20);
    assert_eq!(text(&e.mem, "/src/d/sub/two.txt"), "22");
    assert!(!e.mem2.exists("/dst/d"));
    assert_eq!(e.mem2.trash_len(), 0);
}

#[tokio::test]
async fn files_whose_size_is_unknown_until_read_copy_and_move() {
    let e = env();
    let a = e.mem.seed_file("/src/exported.docx", "the real bytes");
    let b = e.mem.seed_file("/src/other.docx", "more bytes");
    e.mem.set_size_unknown("/src/exported.docx", true);
    e.mem.set_size_unknown("/src/other.docx", true);
    let dst = e.mem2.seed_dir("/dst");
    run(&e, req(OpKind::Copy, &[&a], Some(&dst))).await;
    assert_eq!(text(&e.mem2, "/dst/exported.docx"), "the real bytes");
    run(&e, req(OpKind::Move, &[&b], Some(&dst))).await;
    assert_eq!(text(&e.mem2, "/dst/other.docx"), "more bytes");
    assert!(!e.mem.exists("/src/other.docx"));
}

#[tokio::test]
async fn a_failed_item_in_a_cross_provider_move_keeps_its_source() {
    let e = env();
    e.mem.seed_file("/src/d/a.txt", "a");
    e.mem.seed_file("/src/d/b.txt", "b");
    let d = e.mem.uri("/src/d");
    let dst = e.mem2.seed_dir("/dst");
    let id = e
        .ops
        .submit(
            req(OpKind::Move, &[&d], Some(&dst)).on_error(ErrorPolicy::Skip),
            Origin::user(),
        )
        .unwrap();
    e.ops.pause(&id).unwrap();
    e.ops.wait_for(&id, JobState::Paused).await.unwrap();
    // The write of a.txt fails (after planning): its source must survive.
    e.mem2
        .fail_next("/dst/d/a.txt", VfsError::PermissionDenied("nope".into()));
    e.ops.resume(&id).unwrap();
    let job = completed(&e.ops, &id).await;
    assert_eq!(job.error_count, 1);
    assert_eq!(job.errors[0].code, "permissionDenied");
    assert_eq!(text(&e.mem, "/src/d/a.txt"), "a");
    assert!(!e.mem.exists("/src/d/b.txt"));
    assert_eq!(text(&e.mem2, "/dst/d/b.txt"), "b");
    assert!(!e.mem2.exists("/dst/d/a.txt"));
}

#[tokio::test]
async fn conflicts_wait_for_resolution_then_apply() {
    let e = env();
    let a = e.mem.seed_file("/src/a.txt", "new");
    e.mem.seed_file("/dst/a.txt", "old");
    let dst = e.mem.uri("/dst");
    let id = e
        .ops
        .submit(req(OpKind::Copy, &[&a], Some(&dst)), Origin::user())
        .unwrap();
    let job = e.ops.settle(&id).await.unwrap();
    assert_eq!(job.state, JobState::NeedsResolution);
    assert_eq!(job.conflicts[0].id, "mem:///dst/a.txt");
    assert_eq!(job.conflicts[0].kind, ConflictKind::Exists);
    let plan_id = job.plan_id.unwrap();
    // Never clobbered while waiting.
    assert_eq!(text(&e.mem, "/dst/a.txt"), "old");

    let again = e
        .ops
        .apply(
            &plan_id,
            Resolutions {
                all: Some(ConflictPolicy::KeepBoth),
                ..Default::default()
            },
            Origin::user(),
        )
        .unwrap();
    assert_eq!(again, id);
    let job = completed(&e.ops, &id).await;
    assert_eq!(job.created, ["mem:///dst/a%202.txt"]);
    assert_eq!(text(&e.mem, "/dst/a.txt"), "old");
    assert_eq!(text(&e.mem, "/dst/a 2.txt"), "new");
}

#[tokio::test]
async fn replace_trashes_the_old_target_and_undo_restores_it() {
    let e = env();
    let a = e.mem.seed_file("/src/a.txt", "new");
    e.mem.seed_file("/dst/a.txt", "old");
    let dst = e.mem.uri("/dst");
    run(
        &e,
        req(OpKind::Copy, &[&a], Some(&dst)).conflict(ConflictPolicy::Replace),
    )
    .await;
    assert_eq!(text(&e.mem, "/dst/a.txt"), "new");
    assert_eq!(e.mem.trash_len(), 1);
    undo(&e).await;
    assert_eq!(text(&e.mem, "/dst/a.txt"), "old");
    redo(&e).await;
    assert_eq!(text(&e.mem, "/dst/a.txt"), "new");
    undo(&e).await;
    assert_eq!(text(&e.mem, "/dst/a.txt"), "old");
}

#[tokio::test]
async fn replace_without_trash_uses_the_backup_store() {
    let plain = TestFs {
        no_trash: true,
        ..TestFs::new("plain")
    };
    let p = plain.inner.clone();
    let dir = tempfile::tempdir().unwrap();
    let e = env_with(Some(dir.path().to_owned()), |vfs| {
        vfs.register(Arc::new(plain))
    });
    let a = e.mem.seed_file("/a.txt", "new content");
    p.seed_file("/dst/a.txt", "old content");
    let dst: Url = "plain:///dst".parse().unwrap();
    let job = run(
        &e,
        req(OpKind::Copy, &[&a], Some(&dst)).conflict(ConflictPolicy::Replace),
    )
    .await;
    assert!(job.undoable);
    assert_eq!(text(&p, "/dst/a.txt"), "new content");
    assert_eq!(e.ops.backup_bytes().unwrap(), 11);
    assert_eq!(
        std::fs::read_dir(dir.path().join("backups"))
            .unwrap()
            .count(),
        1
    );

    // Undoing the copy needs a trash for the new file: plain has none, so
    // the undo fails item by item and nothing is lost.
    let id = e.ops.undo(Origin::user()).unwrap();
    let job = e.ops.settle(&id).await.unwrap();
    assert_eq!(job.state, JobState::WaitingForDecision);
    assert_eq!(job.pending_error.as_ref().unwrap().code, "unsupported");
    e.ops
        .resolve(
            &id,
            job.pending_error.unwrap().item_id,
            ErrorDecision::Abort,
            false,
        )
        .unwrap();
    assert_eq!(done(&e.ops, &id).await.state, JobState::Failed);
    assert_eq!(text(&p, "/dst/a.txt"), "new content");
    // The record is still on the undo stack.
    assert_eq!(e.ops.undo_stack().unwrap().undo.len(), 1);
}

#[tokio::test]
async fn restore_backup_round_trip() {
    // A provider without trash whose files can still be trashed by undo:
    // undo of replace = trash the new file + restore the backup. Here the
    // target provider is `mem` with trash hidden only while replacing.
    let plain = TestFs {
        no_trash: true,
        ..TestFs::new("plain")
    };
    let p = plain.inner.clone();
    let e = env_with(None, |vfs| vfs.register(Arc::new(plain)));
    p.seed_file("/f.txt", "v1");
    let src = e.mem.seed_file("/f.txt", "v2");
    let dst: Url = "plain:///".parse().unwrap();
    run(
        &e,
        req(OpKind::Copy, &[&src], Some(&dst)).conflict(ConflictPolicy::Replace),
    )
    .await;
    assert_eq!(text(&p, "/f.txt"), "v2");
    assert_eq!(e.ops.backup_bytes().unwrap(), 2);
    // Swap in a trash-capable provider for the same tree (the user enabled
    // a trash), then undo: the new file is trashed, the backup written back.
    e.vfs.register(Arc::new(p.clone()));
    undo(&e).await;
    assert_eq!(text(&p, "/f.txt"), "v1");
    assert_eq!(e.ops.backup_bytes().unwrap(), 0);
}

#[tokio::test]
async fn undo_refuses_items_that_changed_since() {
    let e = env();
    let f = e.mem.seed_file("/src/f.txt", "1");
    let dst = e.mem.seed_dir("/dst");
    run(&e, req(OpKind::Copy, &[&f], Some(&dst))).await;
    // The copy is edited afterwards.
    e.mem.seed_file("/dst/f.txt", "edited");
    let id = e.ops.undo(Origin::user()).unwrap();
    let job = e.ops.settle(&id).await.unwrap();
    assert_eq!(job.state, JobState::NeedsResolution);
    assert_eq!(job.conflicts[0].kind, ConflictKind::Changed);
    assert_eq!(
        job.conflicts[0].allowed,
        [ConflictPolicy::Skip, ConflictPolicy::Replace]
    );
    // Skip: the edited file stays.
    e.ops
        .apply(
            &job.plan_id.unwrap(),
            Resolutions {
                all: Some(ConflictPolicy::Skip),
                ..Default::default()
            },
            Origin::user(),
        )
        .unwrap();
    completed(&e.ops, &id).await;
    assert_eq!(text(&e.mem, "/dst/f.txt"), "edited");

    // Vanished items are conflicts too.
    let g = e.mem.seed_file("/src/g.txt", "g");
    run(&e, req(OpKind::Copy, &[&g], Some(&dst))).await;
    e.mem.seed_file("/elsewhere", "");
    let cancel = CancellationToken::new();
    e.vfs
        .delete("mem:///dst/g.txt", false, &cancel)
        .await
        .unwrap();
    let id = e.ops.undo(Origin::user()).unwrap();
    let job = e.ops.settle(&id).await.unwrap();
    assert_eq!(job.conflicts[0].kind, ConflictKind::Missing);
    e.ops.cancel(&id).unwrap();
    assert_eq!(done(&e.ops, &id).await.state, JobState::Cancelled);
    // Cancelled before doing anything: the record is back on the stack.
    assert_eq!(e.ops.undo_stack().unwrap().undo.len(), 1);
}

#[tokio::test]
async fn circuit_breaker_pauses_mass_trash_from_plugins_until_a_gesture_confirms() {
    let e = env();
    e.set("ops.circuitBreaker.maxItems", json!(10));
    let mut uris = Vec::new();
    for i in 0..12 {
        uris.push(e.mem.seed_file(&format!("/many/{i}.txt"), "x"));
    }
    let refs: Vec<&Url> = uris.iter().collect();

    // From a plugin: paused.
    let id = e
        .ops
        .submit(req(OpKind::Trash, &refs, None), Origin::plugin("acme.sync"))
        .unwrap();
    let job = e.ops.settle(&id).await.unwrap();
    assert_eq!(job.state, JobState::NeedsConfirmation);
    let c = job.confirmation.unwrap();
    assert_eq!(
        (c.reason, c.items),
        (ConfirmationReason::CircuitBreaker, 12)
    );
    assert_eq!(json!(c)["reason"], "circuitBreaker");
    assert_eq!(e.mem.children("/many").len(), 12);
    // Neither this plugin nor another one can release it.
    assert_eq!(
        e.ops
            .confirm(&id, &Origin::plugin("acme.sync"))
            .unwrap_err()
            .code,
        "forbidden"
    );
    assert_eq!(
        e.ops
            .confirm(&id, &Origin::plugin("acme.other"))
            .unwrap_err()
            .code,
        "forbidden"
    );
    e.ops.confirm(&id, &Origin::user()).unwrap();
    let job = completed(&e.ops, &id).await;
    assert_eq!(job.origin.principal, "acme.sync");
    assert!(e.mem.children("/many").is_empty());
    let activity = e.ops.activity(10).unwrap();
    assert_eq!(activity[0].principal, "acme.sync");
    assert_eq!(activity[0].summary, "Move 12 items to the Trash");
    assert!(activity[0].undoable);

    // The same from a user gesture runs straight away.
    undo(&e).await;
    assert_eq!(e.mem.children("/many").len(), 12);
    run(&e, req(OpKind::Trash, &refs, None)).await;
    assert!(e.mem.children("/many").is_empty());

    // Below the threshold, plugins are not paused.
    let one = e.mem.seed_file("/one", "1");
    let id = e
        .ops
        .submit(
            req(OpKind::Trash, &[&one], None),
            Origin::plugin("acme.sync"),
        )
        .unwrap();
    completed(&e.ops, &id).await;
}

#[tokio::test]
async fn confirm_trash_setting_and_rate_limits() {
    let e = env();
    e.set("ops.confirmTrash", json!(true));
    let f = e.mem.seed_file("/f", "f");
    let id = e
        .ops
        .submit(req(OpKind::Trash, &[&f], None), Origin::user())
        .unwrap();
    let job = e.ops.settle(&id).await.unwrap();
    assert_eq!(
        job.confirmation.unwrap().reason,
        ConfirmationReason::ConfirmTrash
    );
    e.ops.confirm(&id, &Origin::user()).unwrap();
    completed(&e.ops, &id).await;
    let g = e.mem.seed_file("/g", "g");
    let mut r = req(OpKind::Trash, &[&g], None);
    r.options.confirmed = true;
    run(&e, r).await;

    let mut limited = None;
    for i in 0..40 {
        let u = e.mem.seed_file(&format!("/r/{i}"), "x");
        match e
            .ops
            .submit(req(OpKind::Trash, &[&u], None), Origin::plugin("acme.spam"))
        {
            Ok(_) => {}
            Err(err) => {
                limited = Some((i, err.code));
                break;
            }
        }
    }
    assert_eq!(limited, Some((30, ErrorCode::RateLimited)));
    // Other principals have their own bucket; the user is never limited.
    let u = e.mem.seed_file("/r/other", "x");
    e.ops
        .submit(
            req(OpKind::Trash, &[&u], None),
            Origin::plugin("acme.other"),
        )
        .unwrap();
}

#[tokio::test]
async fn delete_permanently_needs_confirmation_and_is_not_undoable() {
    let e = env();
    let f = e.mem.seed_file("/d/f", "f");
    let r = req(OpKind::DeletePermanently, &[&f], None);
    assert_eq!(
        e.ops.submit(r.clone(), Origin::user()).unwrap_err().code,
        "confirmationRequired"
    );
    let mut r = r;
    r.options.confirmed = true;
    let job = run(&e, r).await;
    assert!(!job.undoable && job.undo_id.is_none());
    assert!(!e.mem.exists("/d/f"));
    assert_eq!(e.mem.trash_len(), 0);
    assert!(e.ops.undo_stack().unwrap().undo.is_empty());
    assert!(!e.ops.activity(1).unwrap()[0].undoable);
}

#[tokio::test]
async fn protected_folders_veto_with_attribution() {
    let e = env();
    e.set("ops.protectedFolders", json!(["mem:///data/taxes"]));
    let f = e.mem.seed_file("/data/taxes/2025.pdf", "$");
    let data = e.mem.uri("/data");
    let other = e.mem.seed_file("/data/other.txt", "o");

    for (r, needle) in [
        (req(OpKind::Trash, &[&f], None), "in the protected folder"),
        (
            req(OpKind::Trash, &[&data], None),
            "contains the protected folder",
        ),
        (
            req(OpKind::Move, &[&f], Some(&e.mem.seed_dir("/x"))),
            "cannot move",
        ),
    ] {
        let id = e.ops.submit(r, Origin::user()).unwrap();
        let job = done(&e.ops, &id).await;
        assert_eq!(job.state, JobState::Failed);
        assert_eq!(job.failure.as_ref().unwrap().code, "vetoed");
        let veto = job.veto.unwrap();
        assert_eq!(
            (veto.hook.as_str(), veto.plugin.as_str()),
            (PROTECTED_HOOK_ID, "atomo.ops")
        );
        assert!(veto.reason.contains(needle), "{}", veto.reason);
    }
    assert!(e.mem.exists("/data/taxes/2025.pdf"));
    // Overwriting a protected file with replace is vetoed too.
    let src = e.mem.seed_file("/s/2025.pdf", "!");
    let id = e
        .ops
        .submit(
            req(OpKind::Copy, &[&src], Some(&e.mem.uri("/data/taxes")))
                .conflict(ConflictPolicy::Replace),
            Origin::user(),
        )
        .unwrap();
    assert!(done(&e.ops, &id)
        .await
        .veto
        .unwrap()
        .reason
        .contains("cannot replace"));
    // Copying into it, and touching neighbours, is fine.
    run(
        &e,
        req(OpKind::Copy, &[&src], Some(&e.mem.uri("/data/taxes")))
            .conflict(ConflictPolicy::KeepBoth),
    )
    .await;
    run(&e, req(OpKind::Trash, &[&other], None)).await;
}

struct Recorder {
    name: &'static str,
    log: Arc<Mutex<Vec<String>>>,
    delay: Duration,
    decision: HookDecision,
}

impl OpHook for Recorder {
    fn will_apply<'a>(&'a self, summary: &'a PlanSummary) -> HookFuture<'a, HookDecision> {
        Box::pin(async move {
            self.log
                .lock()
                .push(format!("{}:{}", self.name, summary.matched.len()));
            tokio::time::sleep(self.delay).await;
            self.decision.clone()
        })
    }

    fn did_apply<'a>(&'a self, summary: &'a PlanSummary) -> HookFuture<'a, ()> {
        Box::pin(async move {
            self.log
                .lock()
                .push(format!("did:{}:{}", self.name, summary.kinds.len()));
        })
    }
}

#[tokio::test]
async fn hooks_run_in_order_with_deadlines_and_failure_modes() {
    let e = env();
    let log: Arc<Mutex<Vec<String>>> = Default::default();
    let hook = |name, delay_ms, decision| {
        Arc::new(Recorder {
            name,
            log: log.clone(),
            delay: Duration::from_millis(delay_ms),
            decision,
        })
    };
    let spec = |id: &str, order: HookOrder| HookSpec {
        order,
        deadline_ms: 50,
        ..HookSpec::new(id, "test.plugin")
    };
    e.ops.register_hook_spec(
        spec("t.post", HookOrder::Post),
        hook("post", 0, HookDecision::Allow),
    );
    e.ops.register_hook_spec(
        HookSpec {
            on: vec![crate::HookPhase::WillApply, crate::HookPhase::DidApply],
            ..spec("t.b", HookOrder::Normal)
        },
        hook(
            "b",
            0,
            HookDecision::Annotate {
                notes: vec!["looked".into()],
            },
        ),
    );
    e.ops.register_hook_spec(
        HookSpec {
            before: vec!["t.b".into()],
            ..spec("t.c", HookOrder::Normal)
        },
        hook("c", 0, HookDecision::Allow),
    );
    e.ops.register_hook_spec(
        spec("t.pre", HookOrder::Pre),
        hook("pre", 0, HookDecision::Allow),
    );
    // Only matches *.jpg.
    e.ops.register_hook_spec(
        HookSpec {
            selector: Some(
                atomo_types::Selector::from_value(&json!({"extensions": ["jpg"]})).unwrap(),
            ),
            ..spec("t.jpg", HookOrder::Normal)
        },
        hook("jpg", 0, HookDecision::Allow),
    );
    // Only trash.
    e.ops.register_hook_spec(
        HookSpec {
            ops: vec![OpKind::Trash],
            ..spec("t.trash", HookOrder::Normal)
        },
        hook(
            "trash",
            0,
            HookDecision::Veto {
                reason: "no trash".into(),
            },
        ),
    );
    assert_eq!(
        e.ops.hook_order(),
        [
            PROTECTED_HOOK_ID,
            "t.pre",
            "t.c",
            "t.b",
            "t.jpg",
            "t.trash",
            "t.post"
        ]
    );

    let f = e.mem.seed_file("/a.txt", "a");
    let job = run(&e, req(OpKind::Copy, &[&f], Some(&e.mem.seed_dir("/d")))).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(*log.lock(), ["pre:2", "c:2", "b:2", "post:2", "did:b:1"]);
    assert_eq!(job.notes, ["t.b: looked"]);

    log.lock().clear();
    let id = e
        .ops
        .submit(req(OpKind::Trash, &[&f], None), Origin::user())
        .unwrap();
    let job = done(&e.ops, &id).await;
    let veto = job.veto.unwrap();
    assert_eq!(
        (
            veto.hook.as_str(),
            veto.plugin.as_str(),
            veto.reason.as_str()
        ),
        ("t.trash", "test.plugin", "no trash")
    );
    assert!(e.mem.exists("/a.txt"));
    e.ops.unregister_hook("t.trash");

    // A slow fail-open hook is ignored (with a note); fail-closed vetoes.
    e.ops.register_hook_spec(
        HookSpec {
            on_timeout: FailMode::FailOpen,
            ..spec("t.slow", HookOrder::Normal)
        },
        hook(
            "slow",
            500,
            HookDecision::Veto {
                reason: "too late".into(),
            },
        ),
    );
    let job = run(&e, req(OpKind::Copy, &[&f], Some(&e.mem.seed_dir("/d2")))).await;
    assert!(
        job.notes
            .iter()
            .any(|n| n == "t.slow: timed out after 50 ms; ignored (fail-open)"),
        "{:?}",
        job.notes
    );
    e.ops.register_hook_spec(
        spec("t.slow", HookOrder::Normal),
        hook("slow", 500, HookDecision::Allow),
    );
    let id = e
        .ops
        .submit(
            req(OpKind::Copy, &[&f], Some(&e.mem.seed_dir("/d3"))),
            Origin::user(),
        )
        .unwrap();
    let job = done(&e.ops, &id).await;
    assert_eq!(
        job.veto.unwrap().reason,
        "the hook timed out after 50 ms (fail-closed)"
    );
    assert!(!e.mem.exists("/d3/a.txt"));
}

#[tokio::test]
async fn transient_errors_are_retried_and_failures_follow_the_error_policy() {
    let e = env();
    let a = e.mem.seed_file("/s/a", "a");
    let b = e.mem.seed_file("/s/b", "b");
    let dst = e.mem2.seed_dir("/d");

    let paused = |r: OpRequest| {
        let ops = e.ops.clone();
        async move {
            let id = ops.submit(r, Origin::user()).unwrap();
            ops.pause(&id).unwrap();
            ops.wait_for(&id, JobState::Paused).await.unwrap();
            id
        }
    };

    // busy: retried with backoff, succeeds.
    let id = paused(req(OpKind::Copy, &[&a], Some(&dst))).await;
    e.mem2.fail_next("/d/a", VfsError::Busy("locked".into()));
    e.ops.resume(&id).unwrap();
    let job = completed(&e.ops, &id).await;
    assert_eq!(job.error_count, 0);
    assert_eq!(text(&e.mem2, "/d/a"), "a");

    // ask: waits for a decision; retry succeeds.
    let id = paused(req(OpKind::Copy, &[&b], Some(&dst))).await;
    e.mem2
        .fail_next("/d/b", VfsError::PermissionDenied("no".into()));
    e.ops.resume(&id).unwrap();
    let job = e.ops.settle(&id).await.unwrap();
    assert_eq!(job.state, JobState::WaitingForDecision);
    let item = job.pending_error.unwrap();
    assert_eq!(
        (item.code.as_str(), item.uri.as_str()),
        ("permissionDenied", "mem2:///d/b")
    );
    assert_eq!(
        e.ops
            .resolve(&id, 99, ErrorDecision::Retry, false)
            .unwrap_err()
            .code,
        "invalidState"
    );
    e.ops
        .resolve(&id, item.item_id, ErrorDecision::Retry, false)
        .unwrap();
    let job = completed(&e.ops, &id).await;
    assert_eq!(job.error_count, 0);
    assert_eq!(text(&e.mem2, "/d/b"), "b");

    // abort: the job fails; what was applied before stays (and is undoable).
    let c = e.mem.seed_file("/s/c", "c");
    let z = e.mem.seed_file("/s/z", "z");
    let id = paused(req(OpKind::Copy, &[&c, &z], Some(&dst)).on_error(ErrorPolicy::Abort)).await;
    e.mem2
        .fail_next("/d/z", VfsError::Io("disk on fire".into()));
    e.ops.resume(&id).unwrap();
    let job = done(&e.ops, &id).await;
    assert_eq!(job.state, JobState::Failed);
    assert_eq!(job.failure.unwrap().code, "io");
    assert!(e.mem2.exists("/d/c") && !e.mem2.exists("/d/z"));
    assert!(job.undoable);
    assert!(e.ops.undo_stack().unwrap().undo[0].partial);
}

#[tokio::test]
async fn cancel_mid_transfer_leaves_no_partial_target() {
    let gate = Arc::new(Semaphore::new(0));
    let slow = TestFs {
        gate: Some(gate.clone()),
        ..TestFs::new("slow")
    };
    let waiting = slow.writes_waiting.clone();
    let s = slow.inner.clone();
    let e = env_with(None, |vfs| vfs.register(Arc::new(slow)));
    let big = e.mem.seed_file("/big.bin", vec![7u8; 3 << 20]);
    let small = e.mem.seed_file("/small.bin", "s");
    let dst: Url = "slow:///".parse().unwrap();
    let id = e
        .ops
        .submit(
            req(OpKind::Copy, &[&big, &small], Some(&dst)),
            Origin::user(),
        )
        .unwrap();
    while waiting.load(Ordering::SeqCst) == 0 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert_eq!(e.ops.job(&id).unwrap().state, JobState::Running);
    e.ops.cancel(&id).unwrap();
    gate.add_permits(10);
    let job = done(&e.ops, &id).await;
    assert_eq!(job.state, JobState::Cancelled);
    assert!(s.children("/").is_empty(), "{:?}", s.children("/"));
    assert_eq!(job.progress.bytes_done, 0);
    let failed = e.topics("ops.failed");
    assert_eq!(failed.last().unwrap()["job"]["state"], "cancelled");
}

#[tokio::test]
async fn pause_and_resume_mid_transfer() {
    let gate = Arc::new(Semaphore::new(0));
    let slow = TestFs {
        gate: Some(gate.clone()),
        ..TestFs::new("slow")
    };
    let waiting = slow.writes_waiting.clone();
    let s = slow.inner.clone();
    let e = env_with(None, |vfs| vfs.register(Arc::new(slow)));
    let big = e.mem.seed_file("/big.bin", vec![1u8; 3 << 20]);
    let id = e
        .ops
        .submit(
            req(OpKind::Copy, &[&big], Some(&"slow:///".parse().unwrap())),
            Origin::user(),
        )
        .unwrap();
    while waiting.load(Ordering::SeqCst) == 0 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    e.ops.pause(&id).unwrap();
    gate.add_permits(1);
    let job = e.ops.wait_for(&id, JobState::Paused).await.unwrap();
    assert_eq!(job.progress.bytes_done, 1 << 20);
    assert!(!s.exists("/big.bin"));
    gate.add_permits(10);
    e.ops.resume(&id).unwrap();
    completed(&e.ops, &id).await;
    assert_eq!(s.read_file("/big.bin").unwrap().len(), 3 << 20);
}

#[tokio::test]
async fn journal_detects_interrupted_jobs_after_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let gate = Arc::new(Semaphore::new(0));
    let slow = TestFs {
        gate: Some(gate.clone()),
        ..TestFs::new("slow")
    };
    let waiting = slow.writes_waiting.clone();
    let e = env_with(Some(dir.path().to_owned()), |vfs| {
        vfs.register(Arc::new(slow))
    });
    let a = e.mem.seed_file("/a", "a");
    let b = e.mem.seed_file("/b", "b");
    let dst: Url = "slow:///".parse().unwrap();
    let id = e
        .ops
        .submit(req(OpKind::Copy, &[&a, &b], Some(&dst)), Origin::user())
        .unwrap();
    // The first file is done, the second is mid-write when we "crash".
    gate.add_permits(1);
    while waiting.load(Ordering::SeqCst) == 0 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    // A restart: a second engine opens the same journal while the first is
    // frozen (as if the process had died).
    let restarted = e.reopen(Some(dir.path().to_owned()));
    let interrupted = restarted.interrupted().unwrap();
    assert_eq!(interrupted.len(), 1);
    let i = &interrupted[0];
    assert_eq!((i.job_id.as_str(), i.done_steps), (id.as_str(), 1));
    assert_eq!(i.description, "Copy 2 items to slow:///");
    assert_eq!(i.pending.len(), 1);
    assert_eq!(i.pending[0].target(), "slow:///b");
    // Rollback is an undo of what completed.
    let stack = restarted.undo_stack().unwrap();
    assert_eq!(
        stack.undo[0].description,
        "Copy 2 items to slow:/// (interrupted)"
    );
    assert_eq!(Some(stack.undo[0].id), i.undo_id);
    assert!(restarted.dismiss_interrupted(&id).unwrap());
    assert!(restarted.interrupted().unwrap().is_empty());

    e.ops.cancel(&id).unwrap();
    gate.add_permits(10);
    done(&e.ops, &id).await;
}

#[tokio::test]
async fn undo_history_and_activity_persist_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let e = env_with(Some(dir.path().to_owned()), |_| {});
    let f = e.mem.seed_file("/f", "f");
    run(&e, req(OpKind::Trash, &[&f], None)).await;
    e.set("ops.undoLimit", json!(2));
    for _ in 0..3 {
        run(&e, req(OpKind::CreateDir, &[], Some(&e.mem.uri("/")))).await;
    }
    let reopened = e.reopen(Some(dir.path().to_owned()));
    let stack = reopened.undo_stack().unwrap();
    assert_eq!(stack.undo.len(), 2);
    assert_eq!(stack.undo[0].description, "New Folder “untitled folder 3”");
    assert_eq!(reopened.activity(10).unwrap().len(), 4);
    assert!(reopened.interrupted().unwrap().is_empty());
    let id = reopened.undo(Origin::user()).unwrap();
    completed(&reopened, &id).await;
    assert!(!e.mem.exists("/untitled folder 3"));
}

#[tokio::test]
async fn progress_events_are_coalesced() {
    let e = env();
    for i in 0..200 {
        e.mem.seed_file(&format!("/many/{i:03}"), vec![0u8; 1000]);
    }
    let many = e.mem.uri("/many");
    let dst = e.mem2.seed_dir("/dst");
    let started = std::time::Instant::now();
    let job = run(&e, req(OpKind::Copy, &[&many], Some(&dst))).await;
    let elapsed = started.elapsed();
    assert_eq!(
        (job.progress.items_done, job.progress.items_total),
        (201, 201)
    );
    assert_eq!(
        (job.progress.bytes_done, job.progress.bytes_total),
        (200_000, 200_000)
    );
    let updates: Vec<Value> = e
        .topics("ops.jobUpdated")
        .into_iter()
        .filter(|u| u["id"] == job.id.as_str())
        .collect();
    let allowed = 2 + (elapsed.as_millis() / 100) as usize * 2 + 6;
    assert!(
        updates.len() <= allowed,
        "{} updates in {elapsed:?}",
        updates.len()
    );
    assert_eq!(updates.last().unwrap()["state"], "completed");
    let completed_events = e.topics("ops.completed");
    assert_eq!(completed_events.len(), 1);
    assert_eq!(completed_events[0]["job"]["progress"]["itemsDone"], 201);
    assert!(!e.topics("ops.undoChanged").is_empty());
}

#[tokio::test]
async fn one_job_at_a_time_per_non_local_provider() {
    let gate = Arc::new(Semaphore::new(0));
    let slow = TestFs {
        gate: Some(gate.clone()),
        ..TestFs::new("slow")
    };
    let waiting = slow.writes_waiting.clone();
    let e = env_with(None, |vfs| vfs.register(Arc::new(slow)));
    let a = e.mem.seed_file("/a", "a");
    let b = e.mem.seed_file("/b", "b");
    let other = e.mem2.seed_dir("/x");
    let b2 = e.mem2.seed_file("/b2", "b2");
    let dst: Url = "slow:///".parse().unwrap();
    let first = e
        .ops
        .submit(req(OpKind::Copy, &[&a], Some(&dst)), Origin::user())
        .unwrap();
    while waiting.load(Ordering::SeqCst) == 0 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let second = e
        .ops
        .submit(req(OpKind::Copy, &[&b], Some(&dst)), Origin::user())
        .unwrap();
    e.ops.wait_for(&second, JobState::Queued).await.unwrap();
    // A job on other devices is not held up (mem2 → mem2).
    let third = e
        .ops
        .submit(req(OpKind::Copy, &[&b2], Some(&other)), Origin::user())
        .unwrap();
    completed(&e.ops, &third).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(e.ops.job(&second).unwrap().state, JobState::Queued);
    assert_eq!(e.ops.job(&first).unwrap().state, JobState::Running);
    gate.add_permits(10);
    completed(&e.ops, &first).await;
    completed(&e.ops, &second).await;
}

#[tokio::test]
async fn clipboard_paste_copies_or_moves() {
    let e = env();
    let a = e.mem.seed_file("/a", "a");
    let dst = e.mem.seed_dir("/d");
    e.ops
        .set_clipboard(crate::ClipboardMode::Copy, vec![a.to_string()])
        .unwrap();
    let id = e
        .ops
        .paste(dst.as_str(), ConflictPolicy::Ask, Origin::user())
        .unwrap();
    completed(&e.ops, &id).await;
    assert!(e.mem.exists("/a") && e.mem.exists("/d/a"));
    assert!(e.ops.clipboard().is_some());

    let dst2 = e.mem.seed_dir("/d2");
    e.ops
        .set_clipboard(crate::ClipboardMode::Cut, vec![a.to_string()])
        .unwrap();
    let id = e
        .ops
        .paste(dst2.as_str(), ConflictPolicy::Ask, Origin::user())
        .unwrap();
    completed(&e.ops, &id).await;
    assert!(!e.mem.exists("/a") && e.mem.exists("/d2/a"));
    assert!(e.ops.clipboard().is_none());
    assert_eq!(
        e.ops
            .paste(dst.as_str(), ConflictPolicy::Ask, Origin::user())
            .unwrap_err()
            .code,
        "emptyClipboard"
    );
}

#[tokio::test]
async fn local_disk_copy_rename_and_cross_provider_move() {
    let tmp = tempfile::tempdir().unwrap();
    let e = env_with(None, |vfs| {
        vfs.register(Arc::new(atomo_fs_local::LocalProvider::default()))
    });
    let root = Url::from_directory_path(tmp.path()).unwrap();
    std::fs::create_dir_all(tmp.path().join("src/sub")).unwrap();
    std::fs::write(tmp.path().join("src/a.txt"), "alpha").unwrap();
    std::fs::write(tmp.path().join("src/sub/b.txt"), "beta").unwrap();
    std::fs::create_dir(tmp.path().join("dst")).unwrap();
    let src = root.join("src").unwrap();
    let dst = root.join("dst").unwrap();

    let job = run(&e, req(OpKind::Copy, &[&src], Some(&dst))).await;
    assert_eq!(job.progress.items_total, 4);
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("dst/src/sub/b.txt")).unwrap(),
        "beta"
    );

    let copied = root.join("dst/src/a.txt").unwrap();
    let mut r = req(OpKind::Rename, &[&copied], None);
    r.options.names = vec!["renamed.txt".into()];
    run(&e, r).await;
    assert!(tmp.path().join("dst/src/renamed.txt").exists());
    undo(&e).await;
    assert!(tmp.path().join("dst/src/a.txt").exists());

    // local → mem: streamed, verified, source removed.
    let mem_dst = e.mem.seed_dir("/in");
    run(
        &e,
        req(
            OpKind::Move,
            &[&root.join("dst/src").unwrap()],
            Some(&mem_dst),
        ),
    )
    .await;
    assert!(!tmp.path().join("dst/src").exists());
    assert_eq!(text(&e.mem, "/in/src/sub/b.txt"), "beta");
    // …and back again by undo.
    undo(&e).await;
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("dst/src/a.txt")).unwrap(),
        "alpha"
    );
    assert!(!e.mem.exists("/in/src"));
    // No temp files left behind by the atomic writers.
    let leftovers: Vec<_> = std::fs::read_dir(tmp.path().join("dst/src"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(".atomo-"))
        .collect();
    assert!(leftovers.is_empty());
}
