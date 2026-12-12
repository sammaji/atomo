//! Names and URIs: Unicode, case sensitivity, hostile names and canonical
//! equivalents.

use super::{child, code, content, put, sorted_names, CaseResult, Fixture, Options};
use crate::{uri, Capabilities, WriteOptions};

pub(super) async fn unicode_names(fx: &Fixture, _: &Options) -> CaseResult {
    let candidates = [
        "caf\u{e9}.txt",
        "日本語 ノート.md",
        "emoji 🎉.txt",
        "100% #1 ?&=+.txt",
        "a!b",
        "semi;colon,comma",
        " leading space",
        "tilde~and'quote",
        "Ünïcødé (1)",
    ];
    let mut created = Vec::new();
    for name in candidates.into_iter().filter(|n| crate::is_valid_name(n)) {
        let u = put(fx, name, name.as_bytes()).await?;
        ensure!(
            uri::file_name(&u).as_deref() == Some(name),
            "file_name round trip for {name:?}"
        );
        ensure!(
            content(fx, &u).await? == name.as_bytes(),
            "content of {name:?}"
        );
        let stat = fx
            .vfs
            .stat(&u)
            .await
            .map_err(|e| format!("stat {name:?}: {e}"))?;
        ensure!(
            fx.vfs.same(&u, uri::join(&fx.root, &stat.name).unwrap()),
            "stat name {:?} for {name:?}",
            stat.name
        );
        created.push(name.to_owned());
    }
    let nfc = |s: &str| uri::key(&child(fx, s), false);
    let listed = sorted_names(fx, &fx.root).await?;
    ensure!(
        listed.len() == created.len(),
        "listed {listed:?}, created {created:?}"
    );
    for name in &created {
        ensure!(
            listed.iter().any(|l| nfc(l) == nfc(name)),
            "{name:?} missing from {listed:?}"
        );
    }
    // NFD spelling of an NFC name: one entry (normalization-insensitive volume)
    // or two (byte-exact volume); never an error other than already-exists.
    let nfd = child(fx, "cafe\u{301}.txt");
    let r = fx
        .vfs
        .write(&nfd, b"nfd".to_vec(), WriteOptions::create_new())
        .await;
    ensure!(
        matches!(code(&r), "ok" | "alreadyExists"),
        "NFD twin: {}",
        code(&r)
    );
    Ok(())
}

pub(super) async fn case_sensitivity(fx: &Fixture, _: &Options) -> CaseResult {
    let ci = fx
        .vfs
        .capabilities(&fx.root)
        .map_err(|e| e.to_string())?
        .contains(Capabilities::CASE_INSENSITIVE);
    put(fx, "Case.txt", b"x").await?;
    let other = child(fx, "CASE.TXT");
    let found = fx.vfs.exists(&other).await.map_err(|e| e.to_string())?;
    ensure!(
        found == ci,
        "case-insensitive capability is {ci}, but CASE.TXT exists = {found}"
    );
    ensure!(
        fx.vfs.same(child(fx, "Case.txt"), &other) == ci,
        "Vfs::same disagrees with the capability"
    );
    let r = fx
        .vfs
        .write(&other, b"y".to_vec(), WriteOptions::create_new())
        .await;
    ensure!(
        code(&r) == if ci { "alreadyExists" } else { "ok" },
        "create-new of a case twin: {}",
        code(&r)
    );
    Ok(())
}

pub(super) async fn hostile_names(fx: &Fixture, _: &Options) -> CaseResult {
    for bad in ["a%2Fb", "x%00y", "a%5Cb", "tab%09"] {
        let raw = format!("{}/{bad}", fx.root.as_str().trim_end_matches('/'));
        let r = fx.vfs.create_dir(&raw).await;
        ensure!(code(&r) == "invalidName", "create_dir {bad}: {}", code(&r));
        let r = fx.vfs.write(&raw, vec![], WriteOptions::create_new()).await;
        ensure!(code(&r) == "invalidName", "write {bad}: {}", code(&r));
    }
    for bad in ["..", ".", "", "a/b", "a\\b"] {
        ensure!(uri::join(&fx.root, bad).is_err(), "join accepted {bad:?}");
    }
    // `..` in a URI clamps at the root and never names a new entry here.
    let escaped = format!(
        "{}/../../../../../../../../x",
        fx.root.as_str().trim_end_matches('/')
    );
    ensure!(
        !fx.vfs.same(&escaped, child(fx, "x")),
        "`..` stayed inside the directory"
    );
    ensure!(
        sorted_names(fx, &fx.root).await?.is_empty(),
        "a hostile name created something"
    );
    Ok(())
}

pub(super) async fn canonical_equivalents(fx: &Fixture, _: &Options) -> CaseResult {
    let d = child(fx, "dir");
    fx.vfs.create_dir(&d).await.map_err(|e| e.to_string())?;
    let base = fx.root.as_str().trim_end_matches('/');
    let reference = fx.vfs.stat(&d).await.map_err(|e| e.to_string())?;
    for variant in [
        "dir/",
        "./dir",
        "dir/../dir",
        "%64ir",
        "dir#fragment",
        "dir//",
    ] {
        let u = format!("{base}/{variant}");
        let e = fx
            .vfs
            .stat(&u)
            .await
            .map_err(|e| format!("stat {variant}: {e}"))?;
        ensure!(e == reference, "{variant} → {e:?}");
        ensure!(fx.vfs.same(&u, &d), "{variant} is not the same resource");
    }
    Ok(())
}
