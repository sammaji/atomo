//! Directories and moves: create, delete, rename, copy, trash and restore.

use tokio_util::sync::CancellationToken;

use super::{child, code, content, put, sorted_names, CaseResult, Fixture, Options};
use crate::{uri, CopyOptions, EntryKind, WriteOptions};

pub(super) async fn directory_rules(fx: &Fixture, _: &Options) -> CaseResult {
    let d = child(fx, "d");
    let e = fx.vfs.create_dir(&d).await.map_err(|e| e.to_string())?;
    ensure!(
        e.kind == EntryKind::Directory && &*e.name == "d",
        "create_dir returned {e:?}"
    );
    ensure!(
        fx.vfs.stat(&d).await.map_err(|e| e.to_string())?.is_dir(),
        "stat of a directory"
    );
    ensure!(
        code(&fx.vfs.create_dir(&d).await) == "alreadyExists",
        "create_dir twice"
    );
    let f = put(fx, "f", b"x").await?;
    ensure!(
        code(&fx.vfs.create_dir(&f).await) == "alreadyExists",
        "create_dir over a file"
    );
    let under_file = uri::join(&f, "x").unwrap();
    let r = fx.vfs.create_dir(&under_file).await;
    ensure!(
        matches!(code(&r), "notADirectory" | "not_found"),
        "create_dir under a file: {}",
        code(&r)
    );
    ensure!(
        code(&fx.vfs.list_all(&f).await) == "notADirectory",
        "listing a file"
    );
    let missing = child(fx, "missing");
    ensure!(
        code(&fx.vfs.list_all(&missing).await) == "not_found",
        "listing a missing dir"
    );
    ensure!(
        code(&fx.vfs.stat(&missing).await) == "not_found",
        "stat of a missing entry"
    );
    let deep = uri::join(&missing, "x").unwrap();
    ensure!(
        code(&fx.vfs.create_dir(&deep).await) == "not_found",
        "create_dir in a missing parent"
    );
    let r = fx
        .vfs
        .write(&deep, b"x".to_vec(), WriteOptions::create_new())
        .await;
    ensure!(
        code(&r) == "not_found",
        "write into a missing parent: {}",
        code(&r)
    );
    let all = fx
        .vfs
        .create_dir_all(uri::join(&d, "a").and_then(|a| uri::join(&a, "b")).unwrap())
        .await;
    ensure!(all.map(|e| e.is_dir()).unwrap_or(false), "create_dir_all");
    ensure!(
        fx.vfs.create_dir_all(&d).await.is_ok(),
        "create_dir_all on an existing dir"
    );
    Ok(())
}

pub(super) async fn delete_rules(fx: &Fixture, _: &Options) -> CaseResult {
    let cancel = CancellationToken::new();
    let d = child(fx, "d");
    fx.vfs.create_dir(&d).await.map_err(|e| e.to_string())?;
    let inner = uri::join(&d, "sub").unwrap();
    fx.vfs.create_dir(&inner).await.map_err(|e| e.to_string())?;
    fx.vfs
        .write(
            uri::join(&inner, "f").unwrap(),
            b"x".to_vec(),
            WriteOptions::create_new(),
        )
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        code(&fx.vfs.delete(&d, false, &cancel).await) == "notEmpty",
        "non-recursive delete of a non-empty dir"
    );
    ensure!(
        fx.vfs.exists(&inner).await.unwrap_or(false),
        "a refused delete removed children"
    );
    fx.vfs
        .delete(&d, true, &cancel)
        .await
        .map_err(|e| format!("recursive delete: {e}"))?;
    ensure!(
        !fx.vfs.exists(&d).await.unwrap_or(true),
        "recursive delete left the dir"
    );
    let f = put(fx, "f", b"x").await?;
    fx.vfs
        .delete(&f, false, &cancel)
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        code(&fx.vfs.delete(&f, false, &cancel).await) == "not_found",
        "deleting a missing file"
    );
    let empty = child(fx, "empty");
    fx.vfs.create_dir(&empty).await.map_err(|e| e.to_string())?;
    fx.vfs
        .delete(&empty, false, &cancel)
        .await
        .map_err(|e| format!("delete of an empty dir: {e}"))?;
    Ok(())
}

pub(super) async fn rename_rules(fx: &Fixture, _: &Options) -> CaseResult {
    let a = put(fx, "a", b"A").await?;
    let b = put(fx, "b", b"B").await?;
    let r = fx.vfs.rename(&a, &b, false).await;
    ensure!(
        code(&r) == "alreadyExists",
        "rename onto a file without overwrite: {}",
        code(&r)
    );
    ensure!(
        content(fx, &a).await? == b"A" && content(fx, &b).await? == b"B",
        "a refused rename changed data"
    );
    let e = fx
        .vfs
        .rename(&a, &b, true)
        .await
        .map_err(|e| format!("rename with overwrite: {e}"))?;
    ensure!(&*e.name == "b", "rename returned {:?}", e.name);
    ensure!(content(fx, &b).await? == b"A", "overwrite rename content");
    ensure!(
        !fx.vfs.exists(&a).await.unwrap_or(true),
        "source still exists"
    );
    ensure!(
        code(&fx.vfs.rename(&a, child(fx, "z"), false).await) == "not_found",
        "renaming a missing entry"
    );
    // A directory moves with its contents.
    let d = child(fx, "d");
    fx.vfs.create_dir(&d).await.map_err(|e| e.to_string())?;
    let sub = child(fx, "sub");
    fx.vfs.create_dir(&sub).await.map_err(|e| e.to_string())?;
    fx.vfs
        .rename(&b, uri::join(&d, "b").unwrap(), false)
        .await
        .map_err(|e| e.to_string())?;
    let moved = uri::join(&sub, "d").unwrap();
    fx.vfs
        .rename(&d, &moved, false)
        .await
        .map_err(|e| format!("moving a directory: {e}"))?;
    ensure!(
        content(fx, &uri::join(&moved, "b").unwrap()).await? == b"A",
        "moved dir lost its child"
    );
    let into_missing = uri::join(&child(fx, "missing"), "x").unwrap();
    ensure!(
        code(&fx.vfs.rename(&sub, &into_missing, false).await) == "not_found",
        "rename into a missing parent"
    );
    let r = fx
        .vfs
        .rename(&sub, uri::join(&moved, "x").unwrap(), false)
        .await;
    ensure!(r.is_err(), "moving a directory into itself succeeded");
    Ok(())
}

pub(super) async fn rename_case_only(fx: &Fixture, _: &Options) -> CaseResult {
    let a = put(fx, "readme.md", b"x").await?;
    let b = child(fx, "README.md");
    fx.vfs
        .rename(&a, &b, false)
        .await
        .map_err(|e| format!("case-only rename: {e}"))?;
    ensure!(
        sorted_names(fx, &fx.root).await? == ["README.md"],
        "listing after a case-only rename"
    );
    Ok(())
}

pub(super) async fn concurrent_renames(fx: &Fixture, _: &Options) -> CaseResult {
    for round in 0..5 {
        let a = put(fx, &format!("a{round}"), b"A").await?;
        let b = put(fx, &format!("b{round}"), b"B").await?;
        let c = child(fx, &format!("c{round}"));
        let (ra, rb) = tokio::join!(fx.vfs.rename(&a, &c, false), fx.vfs.rename(&b, &c, false));
        let ok = [ra.is_ok(), rb.is_ok()];
        ensure!(
            ok.iter().filter(|o| **o).count() == 1,
            "round {round}: {} / {}",
            code(&ra),
            code(&rb)
        );
        let (winner, loser, expect) = if ra.is_ok() {
            (b"A", &b, rb)
        } else {
            (b"B", &a, ra)
        };
        ensure!(
            code(&expect) == "alreadyExists",
            "round {round}: loser got {}",
            code(&expect)
        );
        ensure!(
            content(fx, &c).await? == winner,
            "round {round}: target content"
        );
        ensure!(
            fx.vfs.exists(loser).await.unwrap_or(false),
            "round {round}: loser's source vanished"
        );
    }
    Ok(())
}

pub(super) async fn server_side_copy(fx: &Fixture, _: &Options) -> CaseResult {
    let cancel = CancellationToken::new();
    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
    let f = put(fx, "f", &data).await?;
    let g = child(fx, "g");
    let e = fx
        .vfs
        .copy(&f, &g, CopyOptions::default(), &cancel)
        .await
        .map_err(|e| format!("copy: {e}"))?;
    ensure!(
        &*e.name == "g" && e.size == data.len() as u64,
        "copy returned {e:?}"
    );
    ensure!(content(fx, &g).await? == data, "copied content");
    let h = put(fx, "h", b"other").await?;
    let r = fx.vfs.copy(&f, &h, CopyOptions::default(), &cancel).await;
    ensure!(
        code(&r) == "alreadyExists",
        "copy onto a file without overwrite: {}",
        code(&r)
    );
    ensure!(
        content(fx, &h).await? == b"other",
        "a refused copy changed the target"
    );
    let over = CopyOptions {
        overwrite: true,
        recursive: false,
    };
    fx.vfs
        .copy(&f, &h, over, &cancel)
        .await
        .map_err(|e| format!("copy with overwrite: {e}"))?;
    ensure!(content(fx, &h).await? == data, "overwritten copy content");
    // Directories.
    let d = child(fx, "d");
    fx.vfs.create_dir(&d).await.map_err(|e| e.to_string())?;
    let sub = uri::join(&d, "sub").unwrap();
    fx.vfs.create_dir(&sub).await.map_err(|e| e.to_string())?;
    fx.vfs
        .write(
            uri::join(&sub, "y").unwrap(),
            b"Y".to_vec(),
            WriteOptions::create_new(),
        )
        .await
        .map_err(|e| e.to_string())?;
    let e2 = child(fx, "e");
    let r = fx.vfs.copy(&d, &e2, CopyOptions::default(), &cancel).await;
    ensure!(
        code(&r) == "isADirectory",
        "non-recursive copy of a directory: {}",
        code(&r)
    );
    let rec = CopyOptions {
        overwrite: false,
        recursive: true,
    };
    fx.vfs
        .copy(&d, &e2, rec, &cancel)
        .await
        .map_err(|e| format!("recursive copy: {e}"))?;
    let y = uri::join(&uri::join(&e2, "sub").unwrap(), "y").unwrap();
    ensure!(content(fx, &y).await? == b"Y", "recursive copy content");
    let r = fx.vfs.copy(&d, &e2, rec, &cancel).await;
    ensure!(
        code(&r) == "alreadyExists",
        "recursive copy onto an existing dir: {}",
        code(&r)
    );
    let r = fx
        .vfs
        .copy(&d, uri::join(&sub, "inside").unwrap(), rec, &cancel)
        .await;
    ensure!(r.is_err(), "copying a directory into itself succeeded");
    Ok(())
}

pub(super) async fn trash_restore(fx: &Fixture, _: &Options) -> CaseResult {
    let t = put(fx, "trashed.txt", b"keep me").await?;
    let rec = fx.vfs.trash(&t).await.map_err(|e| format!("trash: {e}"))?;
    ensure!(
        fx.vfs.same(&rec.original, &t),
        "record original {}",
        rec.original
    );
    ensure!(
        !fx.vfs.exists(&t).await.unwrap_or(true),
        "trashed file still there"
    );
    // The record survives serialization (the ops journal persists it).
    let rec: crate::TrashRecord =
        serde_json::from_value(serde_json::to_value(&rec).unwrap()).unwrap();
    let e = fx
        .vfs
        .restore(&rec)
        .await
        .map_err(|e| format!("restore: {e}"))?;
    ensure!(&*e.name == "trashed.txt", "restore returned {e:?}");
    ensure!(content(fx, &t).await? == b"keep me", "restored content");
    ensure!(
        code(&fx.vfs.restore(&rec).await) == "not_found",
        "restoring twice"
    );

    // Restore never clobbers.
    let rec = fx.vfs.trash(&t).await.map_err(|e| e.to_string())?;
    put(fx, "trashed.txt", b"newcomer").await?;
    ensure!(
        code(&fx.vfs.restore(&rec).await) == "alreadyExists",
        "restore over a newcomer"
    );
    ensure!(content(fx, &t).await? == b"newcomer", "newcomer clobbered");
    fx.vfs
        .delete(&t, false, &CancellationToken::new())
        .await
        .map_err(|e| e.to_string())?;
    fx.vfs
        .restore(&rec)
        .await
        .map_err(|e| format!("restore after clearing: {e}"))?;
    ensure!(
        content(fx, &t).await? == b"keep me",
        "second restore content"
    );

    // Directories with contents.
    let d = child(fx, "trashed dir");
    fx.vfs.create_dir(&d).await.map_err(|e| e.to_string())?;
    let inner = uri::join(&d, "inner").unwrap();
    fx.vfs
        .write(&inner, b"i".to_vec(), WriteOptions::create_new())
        .await
        .map_err(|e| e.to_string())?;
    let rec = fx
        .vfs
        .trash(&d)
        .await
        .map_err(|e| format!("trash dir: {e}"))?;
    ensure!(
        !fx.vfs.exists(&d).await.unwrap_or(true),
        "trashed dir still there"
    );
    fx.vfs
        .restore(&rec)
        .await
        .map_err(|e| format!("restore dir: {e}"))?;
    ensure!(content(fx, &inner).await? == b"i", "restored dir content");
    ensure!(
        code(&fx.vfs.trash(child(fx, "missing")).await) == "not_found",
        "trashing a missing entry"
    );
    Ok(())
}
