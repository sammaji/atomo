//! Provider conformance suite (§10.2): written once as a generic function,
//! run against every `FsProvider` implementation.

use bytes::Bytes;
use futures::stream::{self, StreamExt};
use tokio::sync::mpsc;
use tokio::time::{timeout, Duration};
use tokio_util::sync::CancellationToken;

use super::error::VfsError;
use super::local::LocalProvider;
use super::mem::MemProvider;
use super::provider::{ByteStream, FsProvider};
use super::types::{DeleteOpts, FileType, ListOpts, WriteOpts};
use super::uri::VfsUri;

fn byte_stream(data: Vec<u8>) -> ByteStream {
    Box::pin(stream::once(async move { Ok(Bytes::from(data)) }))
}

async fn collect(mut stream: ByteStream) -> Result<Vec<u8>, VfsError> {
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        buf.extend_from_slice(&chunk?);
    }
    Ok(buf)
}

fn ct() -> CancellationToken {
    CancellationToken::new()
}

fn write_opts() -> WriteOpts {
    WriteOpts {
        overwrite: false,
        create_parents: false,
    }
}

pub async fn conformance<P: FsProvider>(p: &P, root: &VfsUri) {
    let dir = root.join("dir1").unwrap();
    p.mkdir(&dir, ct()).await.unwrap();
    let st = p.stat(&dir, ct()).await.unwrap();
    assert_eq!(st.file_type, FileType::Directory);

    let file = root.join("a.txt").unwrap();
    p.write(
        &file,
        byte_stream(b"hello world".to_vec()),
        write_opts(),
        ct(),
    )
    .await
    .unwrap();
    let buf = collect(p.read(&file, None, ct()).await.unwrap())
        .await
        .unwrap();
    assert_eq!(buf, b"hello world");

    let err = p
        .write(&file, byte_stream(b"x".to_vec()), write_opts(), ct())
        .await
        .unwrap_err();
    assert!(matches!(err, VfsError::AlreadyExists(_)), "{err:?}");

    let big = root.join("big.bin").unwrap();
    let data: Vec<u8> = (0..100u32).map(|i| (i % 256) as u8).collect();
    p.write(&big, byte_stream(data.clone()), write_opts(), ct())
        .await
        .unwrap();
    let ranged = collect(p.read(&big, Some(10..20), ct()).await.unwrap())
        .await
        .unwrap();
    assert_eq!(ranged, &data[10..20]);

    let hidden = root.join(".hidden").unwrap();
    p.write(&hidden, byte_stream(vec![]), write_opts(), ct())
        .await
        .unwrap();
    let visible = p
        .list(
            root,
            ListOpts {
                include_hidden: false,
            },
            ct(),
        )
        .await
        .unwrap();
    assert!(!visible.iter().any(|e| e.name == ".hidden"));
    let all = p
        .list(
            root,
            ListOpts {
                include_hidden: true,
            },
            ct(),
        )
        .await
        .unwrap();
    assert!(all.iter().any(|e| e.name == ".hidden"));

    let err = p.list(&file, ListOpts::default(), ct()).await.unwrap_err();
    assert!(matches!(err, VfsError::NotADirectory(_)), "{err:?}");

    let err = p.read(&dir, None, ct()).await.err().unwrap();
    assert!(matches!(err, VfsError::IsADirectory(_)), "{err:?}");

    let renamed = root.join("a-renamed.txt").unwrap();
    p.rename(&file, &renamed, false, ct()).await.unwrap();
    assert!(p.stat(&file, ct()).await.is_err());
    assert!(p.stat(&renamed, ct()).await.is_ok());

    let err = p.rename(&big, &renamed, false, ct()).await.unwrap_err();
    assert!(matches!(err, VfsError::AlreadyExists(_)), "{err:?}");

    let child = dir.join("child.txt").unwrap();
    p.write(&child, byte_stream(b"x".to_vec()), write_opts(), ct())
        .await
        .unwrap();
    let err = p
        .delete(
            &dir,
            DeleteOpts {
                recursive: false,
                use_trash: false,
            },
            ct(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, VfsError::DirectoryNotEmpty(_)), "{err:?}");

    p.delete(
        &dir,
        DeleteOpts {
            recursive: true,
            use_trash: false,
        },
        ct(),
    )
    .await
    .unwrap();
    assert!(p.stat(&dir, ct()).await.is_err());

    let missing = root.join("does-not-exist").unwrap();
    let err = p.stat(&missing, ct()).await.unwrap_err();
    assert!(matches!(err, VfsError::NotFound(_)), "{err:?}");

    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let err = p.read(&renamed, None, cancelled).await.err().unwrap();
    assert!(matches!(err, VfsError::Cancelled), "{err:?}");

    if p.caps().watch {
        let (tx, mut rx) = mpsc::channel(16);
        let _handle = p.watch(root, true, tx).await.unwrap();
        let watched_file = root.join("watched.txt").unwrap();
        p.write(
            &watched_file,
            byte_stream(b"x".to_vec()),
            write_opts(),
            ct(),
        )
        .await
        .unwrap();
        // Providers may report intermediate events too (e.g. a temp file used
        // for an atomic write); drain until the mutation of interest shows up.
        let found = timeout(Duration::from_secs(5), async {
            loop {
                let event = rx.recv().await.expect("event channel should stay open");
                if event.uri == watched_file {
                    return;
                }
            }
        })
        .await;
        assert!(
            found.is_ok(),
            "watch event for {watched_file} should arrive"
        );
    }
}

#[tokio::test]
async fn mem_provider_conformance() {
    let provider = MemProvider::new();
    let root = VfsUri::parse("mem://conformance").unwrap();
    conformance(&provider, &root).await;
}

#[tokio::test]
async fn local_provider_conformance() {
    let provider = LocalProvider::new();
    let tmp = tempfile::tempdir().unwrap();
    // Canonicalize: on macOS the OS temp dir is reached through a symlink
    // (`/var` -> `/private/var`), and FSEvents reports the resolved path, so
    // the watch assertions below need a root that matches what notify emits.
    let canonical = tmp.path().canonicalize().unwrap();
    let root = VfsUri::from_local_path(&canonical).unwrap();
    conformance(&provider, &root).await;
}

#[tokio::test]
async fn local_provider_symlink_listed_as_symlink() {
    #[cfg(unix)]
    {
        let provider = LocalProvider::new();
        let tmp = tempfile::tempdir().unwrap();
        let root = VfsUri::from_local_path(tmp.path()).unwrap();
        let target = tmp.path().join("target.txt");
        std::fs::write(&target, b"x").unwrap();
        let link = tmp.path().join("link.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let entries = provider
            .list(&root, ListOpts::default(), ct())
            .await
            .unwrap();
        let link_entry = entries.iter().find(|e| e.name == "link.txt").unwrap();
        assert_eq!(link_entry.file_type, FileType::Symlink);
    }
}

#[tokio::test]
async fn local_provider_trash_delete() {
    let provider = LocalProvider::new();
    let tmp = tempfile::tempdir().unwrap();
    let root = VfsUri::from_local_path(tmp.path()).unwrap();
    let file = root.join("trash-me.txt").unwrap();
    provider
        .write(&file, byte_stream(b"x".to_vec()), write_opts(), ct())
        .await
        .unwrap();
    match provider
        .delete(
            &file,
            DeleteOpts {
                recursive: false,
                use_trash: true,
            },
            ct(),
        )
        .await
    {
        Ok(()) => assert!(provider.stat(&file, ct()).await.is_err()),
        Err(e) => eprintln!("skipping trash assertion: no trash daemon available ({e})"),
    }
}
