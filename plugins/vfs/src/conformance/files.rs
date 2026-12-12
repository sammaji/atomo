//! Files: round trips, partial reads, create-new and overwrite rules, versions
//! and writer abort.

use std::time::Duration;

use super::{child, code, content, put, sorted_names, CaseResult, Fixture, Options};
use crate::{EntryKind, WriteOptions};

pub(super) async fn write_read_stat(fx: &Fixture, _: &Options) -> CaseResult {
    let data: Vec<u8> = (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let u = child(fx, "file.bin");
    let entry = fx
        .vfs
        .write(&u, data.clone(), WriteOptions::create_new())
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        entry.kind == EntryKind::File,
        "commit returned kind {:?}",
        entry.kind
    );
    ensure!(
        entry.size == data.len() as u64,
        "commit returned size {}",
        entry.size
    );
    ensure!(
        &*entry.name == "file.bin",
        "commit returned name {:?}",
        entry.name
    );
    let stat = fx.vfs.stat(&u).await.map_err(|e| e.to_string())?;
    ensure!(
        stat.size == data.len() as u64 && stat.kind == EntryKind::File,
        "stat: {stat:?}"
    );
    ensure!(stat.version != 0, "files must have a version");
    ensure!(
        stat.version == entry.version,
        "commit and stat disagree on the version"
    );
    ensure!(content(fx, &u).await? == data, "read back differs");
    let listed = fx.vfs.list_all(&fx.root).await.map_err(|e| e.to_string())?;
    ensure!(listed.len() == 1, "listing has {} entries", listed.len());
    ensure!(
        listed[0].size == stat.size && listed[0].version == stat.version,
        "list and stat disagree"
    );
    // Empty files exist too.
    let empty = child(fx, "empty");
    fx.vfs
        .write(&empty, vec![], WriteOptions::create_new())
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        content(fx, &empty).await?.is_empty(),
        "empty file is not empty"
    );
    Ok(())
}

pub(super) async fn partial_reads(fx: &Fixture, _: &Options) -> CaseResult {
    let data: Vec<u8> = (0..1000u32).map(|i| i as u8).collect();
    let u = put(fx, "p.bin", &data).await?;
    let mut r = fx.vfs.open_reader(&u).await.map_err(|e| e.to_string())?;
    ensure!(
        r.entry().size == 1000,
        "reader entry size {}",
        r.entry().size
    );
    ensure!(
        r.read_at(10, 5).await.map_err(|e| e.to_string())? == data[10..15],
        "middle read"
    );
    ensure!(
        r.read_at(990, 100).await.map_err(|e| e.to_string())? == data[990..],
        "read past end is short"
    );
    ensure!(
        r.read_at(1000, 10)
            .await
            .map_err(|e| e.to_string())?
            .is_empty(),
        "read at end is empty"
    );
    ensure!(
        r.read_at(5000, 1)
            .await
            .map_err(|e| e.to_string())?
            .is_empty(),
        "read beyond end is empty"
    );
    ensure!(
        r.read_at(0, 3).await.map_err(|e| e.to_string())? == data[..3],
        "backwards seek"
    );
    ensure!(
        fx.vfs
            .read(&u, 500, 0)
            .await
            .map_err(|e| e.to_string())?
            .is_empty(),
        "zero-length read"
    );
    ensure!(
        code(&fx.vfs.open_reader(&fx.root).await) == "isADirectory",
        "reading a directory"
    );
    ensure!(
        code(&fx.vfs.open_reader(child(fx, "missing")).await) == "not_found",
        "reading a missing file"
    );
    ensure!(
        code(&fx.vfs.read_to_end(&u, 999).await) == "tooLarge",
        "read_to_end enforces its limit"
    );
    Ok(())
}

pub(super) async fn create_new_never_clobbers(fx: &Fixture, _: &Options) -> CaseResult {
    let u = put(fx, "x", b"one").await?;
    let r = fx
        .vfs
        .write(&u, b"two".to_vec(), WriteOptions::create_new())
        .await;
    ensure!(
        code(&r) == "alreadyExists",
        "create-new over a file: {}",
        code(&r)
    );
    // The target appears between open and commit: commit must still refuse.
    let late = child(fx, "late");
    let mut w = fx
        .vfs
        .open_writer(&late, WriteOptions::create_new())
        .await
        .map_err(|e| e.to_string())?;
    w.write(b"writer".to_vec())
        .await
        .map_err(|e| e.to_string())?;
    put(fx, "late", b"raced").await?;
    let r = w.commit().await;
    ensure!(
        code(&r) == "alreadyExists",
        "create-new commit over a raced file: {}",
        code(&r)
    );
    ensure!(
        content(fx, &late).await? == b"raced",
        "raced file was clobbered"
    );
    ensure!(content(fx, &u).await? == b"one", "original clobbered");
    // Over a directory.
    let d = child(fx, "d");
    fx.vfs.create_dir(&d).await.map_err(|e| e.to_string())?;
    let r = fx
        .vfs
        .write(&d, b"x".to_vec(), WriteOptions::overwrite())
        .await;
    ensure!(
        matches!(code(&r), "isADirectory" | "alreadyExists"),
        "overwrite of a directory: {}",
        code(&r)
    );
    Ok(())
}

pub(super) async fn overwrite_changes_version(fx: &Fixture, _: &Options) -> CaseResult {
    let u = put(fx, "v", b"first").await?;
    let v1 = fx.vfs.stat(&u).await.map_err(|e| e.to_string())?.version;
    let again = fx.vfs.stat(&u).await.map_err(|e| e.to_string())?.version;
    ensure!(v1 == again, "version is not stable without changes");
    fx.vfs
        .write(&u, b"second, longer".to_vec(), WriteOptions::overwrite())
        .await
        .map_err(|e| e.to_string())?;
    let v2 = fx.vfs.stat(&u).await.map_err(|e| e.to_string())?.version;
    ensure!(v1 != v2, "version unchanged after overwrite");
    ensure!(
        content(fx, &u).await? == b"second, longer",
        "overwrite content"
    );
    Ok(())
}

pub(super) async fn writer_abort_and_drop(fx: &Fixture, _: &Options) -> CaseResult {
    let u = child(fx, "aborted");
    let mut w = fx
        .vfs
        .open_writer(&u, WriteOptions::create_new())
        .await
        .map_err(|e| e.to_string())?;
    w.write(vec![1; 10_000]).await.map_err(|e| e.to_string())?;
    w.write(vec![2; 10_000]).await.map_err(|e| e.to_string())?;
    w.abort().await.map_err(|e| e.to_string())?;
    ensure!(
        !fx.vfs.exists(&u).await.map_err(|e| e.to_string())?,
        "aborted write is visible"
    );
    let mut w = fx
        .vfs
        .open_writer(&u, WriteOptions::create_new())
        .await
        .map_err(|e| e.to_string())?;
    w.write(vec![1; 100]).await.map_err(|e| e.to_string())?;
    drop(w);
    tokio::time::sleep(Duration::from_millis(50)).await;
    ensure!(
        !fx.vfs.exists(&u).await.map_err(|e| e.to_string())?,
        "dropped write is visible"
    );
    let left = sorted_names(fx, &fx.root).await?;
    ensure!(left.is_empty(), "abort left entries behind: {left:?}");
    Ok(())
}
