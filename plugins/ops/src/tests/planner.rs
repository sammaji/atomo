//! The planner, through dry runs (`Ops::plan`).

use super::*;
use crate::model::{Action, ConflictKind, ConflictPolicy, ReplaceMode, Resolutions, Strategy};

fn actions(plan: &crate::Plan) -> Vec<String> {
    plan.steps
        .iter()
        .map(|s| match &s.action {
            Action::Copy {
                from, to, strategy, ..
            } => format!("copy:{strategy:?} {from} -> {to}"),
            Action::Move { from, to, strategy } => format!("move:{strategy:?} {from} -> {to}"),
            Action::CreateDir { uri, scaffold } => {
                format!("mkdir{} {uri}", if *scaffold { "*" } else { "" })
            }
            Action::RemoveDirIfEmpty { uri } => format!("rmdir {uri}"),
            Action::Trash { uri } => format!("trash {uri}"),
            other => format!("{other:?}"),
        })
        .collect()
}

#[tokio::test]
async fn same_provider_copy_is_one_server_side_step_with_walked_totals() {
    let e = env();
    let a = e.mem.seed_file("/src/a/x.txt", "12345");
    e.mem.seed_file("/src/a/sub/y.txt", "123");
    let dir = e.mem.uri("/src/a");
    let dst = e.mem.seed_dir("/dst");
    let plan = e
        .ops
        .plan(
            req(OpKind::Copy, &[&dir, &a], Some(&dst)),
            Resolutions::default(),
        )
        .await
        .unwrap();
    // `a/x.txt` is inside `a`: it travels with it.
    assert_eq!(
        actions(&plan),
        ["copy:ServerCopy mem:///src/a -> mem:///dst/a"]
    );
    assert_eq!((plan.totals.items, plan.totals.bytes), (4, 8));
    assert_eq!(plan.destructive.items, 0);
    assert!(plan.undoable && plan.conflicts.is_empty() && !plan.truncated);
    assert_eq!(plan.description, "Copy 2 items to dst");
}

#[tokio::test]
async fn cross_provider_transfers_expand_into_streamed_steps() {
    let e = env();
    e.mem.seed_file("/src/a/x.txt", "12345");
    e.mem.seed_file("/src/a/sub/y.txt", "123");
    let dir = e.mem.uri("/src/a");
    let dst = e.mem2.seed_dir("/dst");
    let copy = e
        .ops
        .plan(
            req(OpKind::Copy, &[&dir], Some(&dst)),
            Resolutions::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        actions(&copy),
        [
            "mkdir mem2:///dst/a",
            "mkdir* mem2:///dst/a/sub",
            "copy:Stream mem:///src/a/sub/y.txt -> mem2:///dst/a/sub/y.txt",
            "copy:Stream mem:///src/a/x.txt -> mem2:///dst/a/x.txt",
        ]
    );
    // Only the top folder's inverse is journaled: trashing it undoes the rest.
    assert_eq!(
        copy.steps.iter().map(|s| s.undo).collect::<Vec<_>>(),
        [true, false, false, false]
    );
    assert_eq!(copy.totals.bytes, 8);

    let mv = e
        .ops
        .plan(
            req(OpKind::Move, &[&dir], Some(&dst)),
            Resolutions::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        actions(&mv),
        [
            "mkdir* mem2:///dst/a",
            "mkdir* mem2:///dst/a/sub",
            "move:Stream mem:///src/a/sub/y.txt -> mem2:///dst/a/sub/y.txt",
            "rmdir mem:///src/a/sub",
            "move:Stream mem:///src/a/x.txt -> mem2:///dst/a/x.txt",
            "rmdir mem:///src/a",
        ]
    );
    assert!(mv.steps.iter().all(|s| s.undo));

    let same = e
        .ops
        .plan(
            req(OpKind::Move, &[&dir], Some(&e.mem.seed_dir("/other"))),
            Resolutions::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        actions(&same),
        ["move:Rename mem:///src/a -> mem:///other/a"]
    );
}

#[tokio::test]
async fn into_or_onto_itself_is_an_error() {
    let e = env();
    let a = e.mem.seed_dir("/a");
    let inner = e.mem.seed_dir("/a/b");
    for kind in [OpKind::Copy, OpKind::Move] {
        for target in [&a, &inner] {
            let err = e
                .ops
                .plan(req(kind, &[&a], Some(target)), Resolutions::default())
                .await
                .unwrap_err();
            assert_eq!(err.code, "invalidTarget", "{kind:?} into {target}: {err}");
        }
    }
    // Moving into the folder it is already in.
    let f = e.mem.seed_file("/a/f.txt", "x");
    let err = e
        .ops
        .plan(req(OpKind::Move, &[&f], Some(&a)), Resolutions::default())
        .await
        .unwrap_err();
    assert_eq!(err.code, "invalidTarget");
    // Copying onto itself is a conflict that only skip / keep-both resolve.
    let plan = e
        .ops
        .plan(
            req(OpKind::Copy, &[&f], Some(&a)).conflict(ConflictPolicy::Replace),
            Resolutions::default(),
        )
        .await
        .unwrap();
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].kind, ConflictKind::SameItem);
    assert_eq!(
        plan.conflicts[0].allowed,
        [ConflictPolicy::Skip, ConflictPolicy::KeepBoth]
    );
    let plan = e
        .ops
        .plan(
            req(OpKind::Copy, &[&f], Some(&a)).conflict(ConflictPolicy::KeepBoth),
            Resolutions::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        actions(&plan),
        ["copy:ServerCopy mem:///a/f.txt -> mem:///a/f%202.txt"]
    );
}

#[tokio::test]
async fn conflicts_and_policies() {
    let e = env();
    let src = e.mem.seed_dir("/src");
    e.mem.seed_file("/dst/a.txt", "old");
    e.mem.seed_file("/dst/d/keep.txt", "k");
    e.mem.seed_file("/dst/d/same.txt", "old");
    let dst = e.mem.uri("/dst");
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let a = e.mem.seed_file("/src/a.txt", "new");
    e.mem.seed_file("/src/d/same.txt", "new");
    e.mem.seed_file("/src/d/added.txt", "+");
    let d = e.mem.uri("/src/d");
    let _ = src;

    let plan_with = |policy: ConflictPolicy| {
        let r = req(OpKind::Copy, &[&a, &d], Some(&dst)).conflict(policy);
        let ops = e.ops.clone();
        async move { ops.plan(r, Resolutions::default()).await.unwrap() }
    };

    let ask = plan_with(ConflictPolicy::Ask).await;
    assert!(ask.steps.is_empty());
    assert_eq!(
        ask.conflicts
            .iter()
            .map(|c| (c.id.as_str(), c.kind))
            .collect::<Vec<_>>(),
        [
            ("mem:///dst/a.txt", ConflictKind::Exists),
            ("mem:///dst/d", ConflictKind::Exists)
        ]
    );
    assert!(ask.conflicts[1]
        .allowed
        .contains(&ConflictPolicy::MergeFolders));
    assert!(!ask.conflicts[0]
        .allowed
        .contains(&ConflictPolicy::MergeFolders));
    assert_eq!(ask.conflicts[0].target_info.as_ref().unwrap().size, 3);

    let skip = plan_with(ConflictPolicy::Skip).await;
    assert!(skip.steps.is_empty() && skip.conflicts.is_empty());
    assert_eq!(skip.totals.skipped, 2);

    let keep = plan_with(ConflictPolicy::KeepBoth).await;
    assert_eq!(
        actions(&keep),
        [
            "copy:ServerCopy mem:///src/a.txt -> mem:///dst/a%202.txt",
            "copy:ServerCopy mem:///src/d -> mem:///dst/d%202",
        ]
    );

    let replace = plan_with(ConflictPolicy::Replace).await;
    assert_eq!(
        replace.steps.iter().map(|s| s.replace).collect::<Vec<_>>(),
        [Some(ReplaceMode::Trash); 2]
    );
    // Overwrites count as destructive: a.txt, and d with its 2 children.
    assert_eq!(replace.destructive.items, 4);

    // Folder merge: children are planned against the existing folder; the
    // file conflict inside asks (the default for files).
    let merge = plan_with(ConflictPolicy::MergeFolders).await;
    assert_eq!(
        actions(&merge),
        ["copy:ServerCopy mem:///src/d/added.txt -> mem:///dst/d/added.txt"]
    );
    assert_eq!(
        merge
            .conflicts
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        ["mem:///dst/a.txt", "mem:///dst/d/same.txt"]
    );
    // …resolved per conflict ID, with a fallback for the rest.
    let resolved = e
        .ops
        .plan(
            req(OpKind::Copy, &[&a, &d], Some(&dst)).conflict(ConflictPolicy::MergeFolders),
            Resolutions {
                by_id: [
                    ("mem:///dst/d".to_owned(), ConflictPolicy::MergeFolders),
                    ("mem:///dst/d/same.txt".to_owned(), ConflictPolicy::Replace),
                ]
                .into(),
                all: Some(ConflictPolicy::Skip),
            },
        )
        .await
        .unwrap();
    assert!(resolved.conflicts.is_empty());
    assert_eq!(
        actions(&resolved),
        [
            "copy:ServerCopy mem:///src/d/added.txt -> mem:///dst/d/added.txt",
            "copy:ServerCopy mem:///src/d/same.txt -> mem:///dst/d/same.txt",
        ]
    );
    assert_eq!(resolved.steps[1].replace, Some(ReplaceMode::Trash));

    // Replace-if-newer: the sources are newer; folders merge.
    let newer = plan_with(ConflictPolicy::ReplaceIfNewer).await;
    assert_eq!(
        actions(&newer),
        [
            "copy:ServerCopy mem:///src/a.txt -> mem:///dst/a.txt",
            "copy:ServerCopy mem:///src/d/added.txt -> mem:///dst/d/added.txt",
            "copy:ServerCopy mem:///src/d/same.txt -> mem:///dst/d/same.txt",
        ]
    );
    // …and the other way round nothing is newer.
    let back = e
        .ops
        .plan(
            req(OpKind::Copy, &[&e.mem.uri("/dst/a.txt")], Some(&src))
                .conflict(ConflictPolicy::ReplaceIfNewer),
            Resolutions::default(),
        )
        .await
        .unwrap();
    assert!(back.steps.is_empty());
    assert_eq!(back.totals.skipped, 1);
}

#[tokio::test]
async fn two_sources_with_one_name_collide_in_the_plan() {
    let e = env();
    let a = e.mem.seed_file("/a/n.txt", "1");
    let b = e.mem.seed_file("/b/n.txt", "2");
    let dst = e.mem2.seed_dir("/dst");
    let plan = e
        .ops
        .plan(
            req(OpKind::Copy, &[&a, &b], Some(&dst)),
            Resolutions::default(),
        )
        .await
        .unwrap();
    assert_eq!(plan.steps.len(), 1);
    assert_eq!(plan.conflicts.len(), 1);
    assert!(plan.conflicts[0].target_info.is_none());
    let plan = e
        .ops
        .plan(
            req(OpKind::Copy, &[&a, &b], Some(&dst)).conflict(ConflictPolicy::KeepBoth),
            Resolutions::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        actions(&plan),
        [
            "copy:Stream mem:///a/n.txt -> mem2:///dst/n.txt",
            "copy:Stream mem:///b/n.txt -> mem2:///dst/n%202.txt",
        ]
    );
}

#[tokio::test]
async fn trash_counts_trees_and_refuses_providers_without_trash() {
    let e = env_with(None, |vfs| {
        vfs.register(Arc::new(TestFs {
            no_trash: true,
            ..TestFs::new("plain")
        }))
    });
    e.mem.seed_file("/t/a/1", "abc");
    e.mem.seed_file("/t/a/2", "de");
    let plan = e
        .ops
        .plan(
            req(OpKind::Trash, &[&e.mem.uri("/t/a")], None),
            Resolutions::default(),
        )
        .await
        .unwrap();
    assert_eq!(actions(&plan), ["trash mem:///t/a"]);
    assert_eq!((plan.destructive.items, plan.destructive.bytes), (3, 5));
    assert!(plan.undoable);

    let plain: Url = "plain:///x".parse().unwrap();
    let err = e
        .ops
        .plan(req(OpKind::Trash, &[&plain], None), Resolutions::default())
        .await
        .unwrap_err();
    assert_eq!(err.code, "unsupported");

    let mut del = req(OpKind::DeletePermanently, &[&e.mem.uri("/t/a")], None);
    assert_eq!(
        e.ops
            .plan(del.clone(), Resolutions::default())
            .await
            .unwrap_err()
            .code,
        "confirmationRequired"
    );
    del.options.confirmed = true;
    let plan = e.ops.plan(del, Resolutions::default()).await.unwrap();
    assert!(plan.destructive.permanent && !plan.undoable);
}

#[tokio::test]
async fn rename_plans_case_only_and_noop_and_conflicts() {
    let e = env();
    let a = e.mem.seed_file("/r/a.txt", "a");
    e.mem.seed_file("/r/b.txt", "b");
    let mut r = req(OpKind::Rename, &[&a], None);
    r.options.names = vec!["b.txt".into()];
    let plan = e.ops.plan(r.clone(), Resolutions::default()).await.unwrap();
    assert_eq!(plan.conflicts.len(), 1);
    assert!(!plan.conflicts[0]
        .allowed
        .contains(&ConflictPolicy::MergeFolders));
    r.options.names = vec!["a.txt".into()];
    let plan = e.ops.plan(r.clone(), Resolutions::default()).await.unwrap();
    assert!(plan.steps.is_empty() && plan.totals.skipped == 1);
    r.options.names = vec!["A.TXT".into()];
    let plan = e.ops.plan(r.clone(), Resolutions::default()).await.unwrap();
    assert_eq!(
        actions(&plan),
        ["move:Rename mem:///r/a.txt -> mem:///r/A.TXT"]
    );
    r.options.names = vec!["../escape".into()];
    assert_eq!(
        e.ops
            .plan(r, Resolutions::default())
            .await
            .unwrap_err()
            .code,
        "invalidName"
    );
}

#[tokio::test]
async fn new_folder_and_file_pick_free_names_and_templates() {
    let e = env();
    let p = e.mem.seed_dir("/p");
    e.mem.seed_dir("/p/untitled folder");
    let plan = e
        .ops
        .plan(
            req(OpKind::CreateDir, &[], Some(&p)),
            Resolutions::default(),
        )
        .await
        .unwrap();
    assert_eq!(actions(&plan), ["mkdir mem:///p/untitled%20folder%202"]);
    assert_eq!(plan.description, "New Folder “untitled folder 2”");

    e.ops.set_templates(
        [(
            "md".to_owned(),
            crate::Template {
                name: "untitled.md".into(),
                content: "# Hi\n".into(),
            },
        )]
        .into(),
    );
    let mut r = req(OpKind::CreateFile, &[], Some(&p));
    r.options.template = Some("md".into());
    let plan = e.ops.plan(r, Resolutions::default()).await.unwrap();
    assert_eq!(
        plan.steps[0].action,
        Action::CreateFile {
            uri: "mem:///p/untitled.md".into(),
            content: Some("# Hi\n".into())
        }
    );
    let _ = Strategy::Stream;
}
