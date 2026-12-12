//! The `container` kit: listing, stat and reads through the
//! VFS router exactly as the app uses them, malicious names (Zip Slip),
//! truncated and corrupt archives (with a mutation corpus), nesting, ZIP64,
//! encrypted entries and huge-count limits.
//!
//! The archives are ZIP files, or ustar files when the plugin's container
//! is a `tar` one (its scheme or selector extensions say `tar`). The
//! ZIP-only cases (ZIP64, self-extracting prefixes, encryption, lying entry
//! counts) are skipped for tar; every other case runs for both formats.

use std::sync::Arc;
use std::time::Instant;

use atomo_fs_memory::MemFs;
use atomo_vfs::{uri, EntryKind, Url, Vfs, VfsError};

use super::targen::TarBuilder;
use super::zipgen::{Method, Rng, ZipBuilder};
use super::{case, ensure, is_trap, Report, Subject};
use crate::container::WasmContainer;
use crate::World;

/// The archive format the kit writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Zip,
    Tar,
}

impl Format {
    fn ext(self) -> &'static str {
        match self {
            Format::Zip => "zip",
            Format::Tar => "tar",
        }
    }
}

/// A ZIP or tar writer behind one interface (`method` only matters for ZIP).
enum Builder {
    Zip(ZipBuilder),
    Tar(TarBuilder),
}

impl Builder {
    fn new(format: Format) -> Builder {
        match format {
            Format::Zip => Builder::Zip(ZipBuilder::new()),
            Format::Tar => Builder::Tar(TarBuilder::new()),
        }
    }

    fn file(&mut self, name: impl AsRef<[u8]>, data: &[u8], method: Method) -> &mut Self {
        match self {
            Builder::Zip(z) => {
                z.file(name, data, method);
            }
            Builder::Tar(t) => {
                t.file(name, data);
            }
        }
        self
    }

    fn dir(&mut self, name: impl AsRef<[u8]>) -> &mut Self {
        match self {
            Builder::Zip(z) => {
                z.dir(name);
            }
            Builder::Tar(t) => {
                t.dir(name);
            }
        }
        self
    }

    fn finish(self) -> Vec<u8> {
        match self {
            Builder::Zip(z) => z.finish(),
            Builder::Tar(t) => t.finish(),
        }
    }
}

struct Fx {
    vfs: Arc<Vfs>,
    mem: MemFs,
    scheme: String,
}

impl Fx {
    fn new(subject: &Subject, scheme: &str) -> Fx {
        let vfs = Arc::new(Vfs::new());
        let mem = MemFs::new();
        vfs.register(Arc::new(mem.clone()));
        atomo_vfs::container::register(
            &vfs,
            scheme,
            Arc::new(WasmContainer::new(subject.runtime())),
        );
        Fx {
            vfs,
            mem,
            scheme: scheme.to_owned(),
        }
    }

    /// Seed `bytes` as `/name` and return the container root URI.
    fn archive(&self, name: &str, bytes: Vec<u8>) -> Url {
        let outer = self.mem.seed_file(&format!("/{name}"), bytes);
        uri::container_uri(&self.scheme, &outer, "/").unwrap()
    }

    fn at(&self, root: &Url, inner: &str) -> Url {
        let parts = uri::split_container(root).unwrap();
        uri::container_uri(&self.scheme, &Url::parse(parts.outer).unwrap(), inner).unwrap()
    }

    async fn names(&self, dir: &Url) -> Result<Vec<String>, VfsError> {
        let mut names: Vec<String> = self
            .vfs
            .list_all(dir)
            .await?
            .into_iter()
            .map(|e| e.name.to_string())
            .collect();
        names.sort();
        Ok(names)
    }
}

fn no_trap(e: &VfsError) -> Result<(), String> {
    let m = e.to_string();
    ensure!(
        !is_trap(&m),
        "the plugin trapped instead of returning an error: {m}"
    );
    Ok(())
}

fn sample(format: Format) -> Vec<u8> {
    let mut z = Builder::new(format);
    z.file("readme.txt", b"hello archive", Method::Stored)
        .dir("docs/")
        .file("docs/guide.md", &guide(), Method::Deflate)
        .file("docs/deep/nested/file.bin", &[7u8; 3000], Method::Deflate)
        .file("implied/only/child.txt", b"implied parents", Method::Stored)
        .file("caf\u{e9} \u{65e5}\u{672c}.txt", b"unicode", Method::Stored);
    z.finish()
}

fn guide() -> Vec<u8> {
    (0..20_000u32)
        .flat_map(|i| format!("line {i}\n").into_bytes())
        .collect()
}

pub async fn run(dir: &std::path::Path) -> Result<Report, String> {
    let subject = Subject::load(dir, &[World::ContainerProvider, World::ContainerProvider01])?;
    let contribution = subject
        .manifest
        .contributes
        .get(atomo_vfs::container::CONTAINERS_POINT)
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .cloned()
        .unwrap_or_default();
    let scheme = contribution
        .get("scheme")
        .and_then(|s| s.as_str())
        .ok_or("the plugin contributes no `atomo.vfs/containers` scheme")?
        .to_owned();
    let tar = scheme == "tar"
        || contribution
            .pointer("/selector/extensions")
            .and_then(|e| e.as_array())
            .is_some_and(|e| e.iter().any(|x| x.as_str() == Some("tar")));
    let format = if tar { Format::Tar } else { Format::Zip };
    let mut r = Report {
        kit: "container",
        plugin: subject.manifest.id.clone(),
        ..Report::default()
    };
    let s = &subject;
    let sc = scheme.as_str();
    let fmt = format;
    let ext = format.ext();
    if format == Format::Tar {
        r.notes.push(
            "tar (ustar) archives: the ZIP-only cases are skipped (zip64-and-prefixed, encrypted-entries, huge-count-limits)".into(),
        );
    }

    case(&mut r, "list-stat-read", || async {
        let fx = Fx::new(s, sc);
        let root = fx.archive(&format!("a.{ext}"), sample(fmt));
        let names = fx.names(&root).await.map_err(|e| e.to_string())?;
        ensure!(
            names
                == [
                    "caf\u{e9} \u{65e5}\u{672c}.txt",
                    "docs",
                    "implied",
                    "readme.txt"
                ],
            "root lists {names:?}"
        );
        let readme = fx.at(&root, "/readme.txt");
        let e = fx.vfs.stat(&readme).await.map_err(|e| e.to_string())?;
        ensure!(
            e.kind == EntryKind::File && e.size == 13,
            "stat readme: {e:?}"
        );
        ensure!(e.version != 0, "entries need a version");
        let body = fx
            .vfs
            .read_to_end(&readme, 1 << 20)
            .await
            .map_err(|e| e.to_string())?;
        ensure!(body == b"hello archive", "read readme: {body:?}");
        let docs = fx
            .vfs
            .stat(fx.at(&root, "/docs"))
            .await
            .map_err(|e| e.to_string())?;
        ensure!(docs.kind == EntryKind::Directory, "docs is a directory");
        let root_entry = fx.vfs.stat(&root).await.map_err(|e| e.to_string())?;
        ensure!(
            root_entry.kind == EntryKind::Directory,
            "the container root is a directory"
        );
        Ok(())
    })
    .await;

    case(&mut r, "implied-directories", || async {
        let fx = Fx::new(s, sc);
        let root = fx.archive(&format!("a.{ext}"), sample(fmt));
        let only = fx
            .names(&fx.at(&root, "/implied/only"))
            .await
            .map_err(|e| e.to_string())?;
        ensure!(only == ["child.txt"], "implied/only lists {only:?}");
        let deep = fx
            .names(&fx.at(&root, "/docs/deep"))
            .await
            .map_err(|e| e.to_string())?;
        ensure!(deep == ["nested"], "docs/deep lists {deep:?}");
        Ok(())
    })
    .await;

    case(&mut r, "partial-and-random-reads", || async {
        let fx = Fx::new(s, sc);
        let root = fx.archive(&format!("a.{ext}"), sample(fmt));
        let target = fx.at(&root, "/docs/guide.md");
        let want = guide();
        let mut rng = Rng(42);
        for _ in 0..12 {
            let off = rng.below(want.len() + 10) as u64;
            let len = rng.below(70_000);
            let got = fx
                .vfs
                .read(&target, off, len)
                .await
                .map_err(|e| e.to_string())?;
            let start = (off as usize).min(want.len());
            let end = (start + len).min(want.len());
            ensure!(
                got == want[start..end],
                "read({off}, {len}) returned {} bytes",
                got.len()
            );
        }
        let all = fx
            .vfs
            .read_to_end(&target, 1 << 20)
            .await
            .map_err(|e| e.to_string())?;
        ensure!(all == want, "a full sequential read matches");
        Ok(())
    })
    .await;

    case(&mut r, "errors", || async {
        let fx = Fx::new(s, sc);
        let root = fx.archive(&format!("a.{ext}"), sample(fmt));
        let missing = fx.vfs.stat(fx.at(&root, "/nope.txt")).await;
        ensure!(
            matches!(missing, Err(VfsError::NotFound(_))),
            "stat missing: {missing:?}"
        );
        let list_file = fx.vfs.list_all(fx.at(&root, "/readme.txt")).await;
        ensure!(
            matches!(list_file, Err(VfsError::NotADirectory(_))),
            "listing a file: {list_file:?}"
        );
        let read_dir = fx.vfs.read(fx.at(&root, "/docs"), 0, 10).await;
        ensure!(
            matches!(read_dir, Err(VfsError::IsADirectory(_))),
            "reading a directory: {read_dir:?}"
        );
        let not_zip = fx.archive(&format!("text.{ext}"), b"just text, no archive".to_vec());
        match fx.vfs.list_all(&not_zip).await {
            Ok(v) => return Err(format!("a non-archive listed {} entries", v.len())),
            Err(e) => no_trap(&e)?,
        }
        Ok(())
    })
    .await;

    case(&mut r, "zip-slip-names", || async {
        let fx = Fx::new(s, sc);
        let mut z = Builder::new(fmt);
        for name in [
            "../evil.txt",
            "../../etc/passwd",
            "a/../../b.txt",
            "/abs.txt",
            "dir\\..\\..\\win.txt",
            "ctl\u{1}name.txt",
            "./dot/./x.txt",
            "ok.txt",
        ] {
            z.file(name, b"x", Method::Stored);
        }
        let root = fx.archive(&format!("slip.{ext}"), z.finish());
        let all = fx.vfs.list_all(&root).await.map_err(|e| e.to_string())?;
        for e in &all {
            ensure!(
                uri::is_valid_name(&e.name),
                "an invalid name reached the caller: {:?}",
                e.name
            );
        }
        let names = fx.names(&root).await.map_err(|e| e.to_string())?;
        ensure!(
            names.contains(&"ok.txt".to_owned()),
            "ok.txt is listed: {names:?}"
        );
        ensure!(
            names.contains(&"abs.txt".to_owned()),
            "/abs.txt stays inside: {names:?}"
        );
        ensure!(
            names.contains(&"dot".to_owned()),
            "./ segments are dropped: {names:?}"
        );
        // `..` in a URI clamps at the container root: it never reaches the outer folder.
        let escaped = fx.vfs.stat(fx.at(&root, "/../evil.txt")).await;
        ensure!(
            matches!(escaped, Err(VfsError::NotFound(_))),
            "`!/../evil.txt` resolved to something: {escaped:?}"
        );
        let clamped =
            uri::canonicalize(&format!("{root}../../outer.txt")).map_err(|e| e.to_string())?;
        ensure!(
            clamped.as_str().starts_with(root.as_str()),
            "canonicalization keeps `..` inside the container: {clamped}"
        );
        Ok(())
    })
    .await;

    case(&mut r, "nested-archives", || async {
        let fx = Fx::new(s, sc);
        let mut inner = Builder::new(fmt);
        inner.file("deep/inner.txt", b"from the inner archive", Method::Deflate);
        let mut outer = Builder::new(fmt);
        outer
            .file(format!("inner.{ext}"), &inner.finish(), Method::Deflate)
            .file("outer.txt", b"outer", Method::Stored);
        let root = fx.archive(&format!("outer.{ext}"), outer.finish());
        let inner_file = fx.at(&root, &format!("/inner.{ext}"));
        let nested = uri::container_uri(sc, &inner_file, "/").map_err(|e| e.to_string())?;
        ensure!(
            nested.as_str().starts_with(&format!("{sc}:{sc}:mem:")),
            "nested URI: {nested}"
        );
        let names = fx.names(&nested).await.map_err(|e| e.to_string())?;
        ensure!(names == ["deep"], "nested root lists {names:?}");
        let target =
            uri::container_uri(sc, &inner_file, "/deep/inner.txt").map_err(|e| e.to_string())?;
        let body = fx
            .vfs
            .read_to_end(&target, 1 << 20)
            .await
            .map_err(|e| e.to_string())?;
        ensure!(body == b"from the inner archive", "nested read: {body:?}");
        Ok(())
    })
    .await;

    if format == Format::Zip {
        case(&mut r, "zip64-and-prefixed", || async {
            let fx = Fx::new(s, sc);
            let mut z = ZipBuilder::zip64();
            z.file("big/one.txt", b"zip64 entry", Method::Deflate);
            let root = fx.archive("z64.zip", z.finish());
            let body = fx
                .vfs
                .read_to_end(fx.at(&root, "/big/one.txt"), 1024)
                .await
                .map_err(|e| format!("zip64: {e}"))?;
            ensure!(body == b"zip64 entry", "zip64 read: {body:?}");
            let mut z = ZipBuilder::new().prefix(&[0x4d, 0x5a, 0x90, 0, 3, 0, 0, 0].repeat(64));
            z.file("sfx.txt", b"self-extracting", Method::Stored);
            let root = fx.archive("sfx.zip", z.finish());
            let body = fx
                .vfs
                .read_to_end(fx.at(&root, "/sfx.txt"), 1024)
                .await
                .map_err(|e| format!("prefixed: {e}"))?;
            ensure!(body == b"self-extracting", "prefixed read: {body:?}");
            Ok(())
        })
        .await;

        case(&mut r, "encrypted-entries", || async {
            let fx = Fx::new(s, sc);
            let mut z = ZipBuilder::new();
            z.encrypted("secret.txt", b"ciphertext")
                .file("plain.txt", b"plain", Method::Stored);
            let root = fx.archive("enc.zip", z.finish());
            let names = fx.names(&root).await.map_err(|e| e.to_string())?;
            ensure!(
                names == ["plain.txt", "secret.txt"],
                "lists both: {names:?}"
            );
            match fx.vfs.read(fx.at(&root, "/secret.txt"), 0, 100).await {
                Ok(b) => return Err(format!("an encrypted entry was read ({} bytes)", b.len())),
                Err(e) => no_trap(&e)?,
            }
            Ok(())
        })
        .await;
    }

    case(&mut r, "truncated-archives", || async {
        let full = sample(fmt);
        for cut in [0, 4, 30, full.len() / 2, full.len() - 30, full.len() - 1] {
            let fx = Fx::new(s, sc);
            let root = fx.archive(&format!("cut.{ext}"), full[..cut].to_vec());
            if let Err(e) = fx.vfs.list_all(&root).await {
                no_trap(&e)?;
            }
        }
        Ok(())
    })
    .await;

    if format == Format::Zip {
        case(&mut r, "huge-count-limits", || async {
            let fx = Fx::new(s, sc);
            let mut z = ZipBuilder::new();
            z.file("a.txt", b"a", Method::Stored);
            let liar = z.finish_claiming(Some(50_000_000));
            let root = fx.archive("liar.zip", liar);
            let started = Instant::now();
            match fx.vfs.list_all(&root).await {
                Ok(v) => return Err(format!("a 50M-entry claim listed {} entries", v.len())),
                Err(e) => no_trap(&e)?,
            }
            ensure!(
                started.elapsed().as_secs() < 2,
                "rejecting a lying count took {:?}",
                started.elapsed()
            );
            Ok(())
        })
        .await;
    }

    let mut paging_note = None;
    case(&mut r, "many-entries", || async {
        let fx = Fx::new(s, sc);
        let mut z = Builder::new(fmt);
        let n = 20_000;
        for i in 0..n {
            z.file(format!("many/f{i:05}.txt"), b"", Method::Stored);
        }
        let root = fx.archive(&format!("many.{ext}"), z.finish());
        let started = Instant::now();
        let all = fx
            .vfs
            .list_all(fx.at(&root, "/many"))
            .await
            .map_err(|e| e.to_string())?;
        ensure!(all.len() == n, "listed {} of {n}", all.len());
        paging_note = Some(format!("{n} entries listed in {:?}", started.elapsed()));
        Ok(())
    })
    .await;
    r.notes.extend(paging_note);

    case(&mut r, "corrupt-corpus", || async {
        let base = sample(fmt);
        let mut rng = Rng(0x5eed);
        let mut corpus: Vec<Vec<u8>> = (0..48).map(|i| rng.mutate(&base, 1 + i % 8)).collect();
        // Mutations concentrated in the central directory and end record.
        let tail = base.len().saturating_sub(400);
        for _ in 0..24 {
            let mut v = base.clone();
            for _ in 0..4 {
                let at = tail + rng.below(base.len() - tail);
                v[at] = rng.next_u64() as u8;
            }
            corpus.push(v);
        }
        corpus.extend((0..8).map(|i| rng.bytes(64 << i)));
        for (i, bytes) in corpus.into_iter().enumerate() {
            let fx = Fx::new(s, sc);
            let root = fx.archive(&format!("fuzz{i}.{ext}"), bytes);
            let listed = match fx.vfs.list_all(&root).await {
                Ok(v) => v,
                Err(e) => {
                    no_trap(&e).map_err(|m| format!("sample {i}: {m}"))?;
                    continue;
                }
            };
            for e in listed.iter().filter(|e| e.kind == EntryKind::File) {
                let target = uri::join(&root, &e.name).map_err(|e| e.to_string())?;
                if let Err(err) = fx.vfs.read_to_end(&target, 1 << 20).await {
                    no_trap(&err).map_err(|m| format!("sample {i}, {}: {m}", e.name))?;
                }
            }
        }
        Ok(())
    })
    .await;

    Ok(r)
}
