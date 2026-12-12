//! Confinement: a plugin principal granted one folder cannot leave it
//! through `..`, absolute or relative symlinks, or a symlink swapped in
//! between the check and the open.

use std::path::Path;
use std::time::Duration;

use atomo_kernel::{Kernel, Principal, Scope};
use atomo_vfs::conformance::{self, Fixture, Options};
use atomo_vfs::{uri, ScopedVfs, VfsError, VfsPlugin, WriteOptions};

use crate::*;

pub(super) struct World {
    pub(super) kernel: Kernel,
    pub(super) vfs: Arc<Vfs>,
    /// The granted folder and a sibling that is not granted.
    pub(super) root: PathBuf,
    pub(super) outside: PathBuf,
    _tmp: tempfile::TempDir,
}

pub(super) fn url(p: &Path) -> String {
    uri::canonicalize(Url::from_file_path(p).unwrap().as_str())
        .unwrap()
        .to_string()
}

impl World {
    pub(super) fn new() -> World {
        let tmp = tempfile::tempdir().unwrap();
        // Real paths: on macOS the temp dir lives behind the /var symlink.
        let base = fs::canonicalize(tmp.path()).unwrap();
        let (root, outside) = (base.join("granted"), base.join("outside"));
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(root.join("sub/inside.txt"), b"inside").unwrap();
        fs::write(outside.join("secret.txt"), b"SECRET").unwrap();
        let kernel = Kernel::builder(tokio::runtime::Handle::current())
            .native(VfsPlugin)
            .native(FsLocalPlugin)
            .start()
            .unwrap();
        let vfs = kernel.service::<Vfs>().unwrap();
        World {
            kernel,
            vfs,
            root,
            outside,
            _tmp: tmp,
        }
    }

    pub(super) fn grant(&self, right: &str, dir: &Path) {
        self.kernel
            .broker()
            .grant_standing(&self.who(), right, Scope::Tree(url(dir)), "user", false)
            .unwrap();
    }

    pub(super) fn who(&self) -> Principal {
        Principal::Plugin("acme.reader".into())
    }

    pub(super) fn scoped(&self) -> ScopedVfs {
        self.vfs.scoped(self.kernel.broker(), self.who())
    }
}

fn denied<T: std::fmt::Debug>(r: Result<T, VfsError>) -> bool {
    matches!(r, Err(VfsError::PermissionDenied(_)))
}

#[cfg(unix)]
pub(super) fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn reads_inside_the_grant_and_nothing_else() {
    let w = World::new();
    w.grant("fs.read", &w.root);
    let s = w.scoped();
    let inside = url(&w.root.join("sub/inside.txt"));
    assert_eq!(s.read_to_end(&inside, 100).await.unwrap(), b"inside");
    assert!(s.stat(url(&w.root)).await.is_ok());
    let names: Vec<String> = s
        .list_all(url(&w.root))
        .await
        .unwrap()
        .iter()
        .map(|e| e.name.to_string())
        .collect();
    assert_eq!(names, ["sub"]);
    // Out of scope: denied by the broker.
    assert!(denied(
        s.read_to_end(url(&w.outside.join("secret.txt")), 100).await
    ));
    // `..` is resolved (and clamped) before anything is checked.
    let dotdot = format!("{}/../outside/secret.txt", url(&w.root));
    assert!(denied(s.read_to_end(&dotdot, 100).await));
    // No write grant.
    assert!(denied(
        s.write(
            url(&w.root.join("new.txt")),
            b"x".to_vec(),
            WriteOptions::create_new()
        )
        .await
    ));
    // The user is not confined.
    let user = w.vfs.scoped(w.kernel.broker(), Principal::User);
    assert!(user.is_unrestricted());
    assert_eq!(
        user.read_to_end(url(&w.outside.join("secret.txt")), 100)
            .await
            .unwrap(),
        b"SECRET"
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn symlinks_cannot_escape_the_grant() {
    let w = World::new();
    w.grant("fs.read", &w.root);
    w.grant("fs.write", &w.root);
    symlink(w.outside.join("secret.txt"), w.root.join("abs"));
    symlink("../outside/secret.txt", w.root.join("rel"));
    symlink(&w.outside, w.root.join("dirlink"));
    symlink("sub/inside.txt", w.root.join("ok"));
    let s = w.scoped();
    let at = |p: &str| url(&w.root.join(p));
    // The broker sees `granted/abs` (lexically inside); the provider refuses
    // to follow it out.
    assert!(denied(s.read_to_end(at("abs"), 100).await));
    assert!(denied(s.read_to_end(at("rel"), 100).await));
    assert!(denied(s.read_to_end(at("dirlink/secret.txt"), 100).await));
    assert!(denied(s.stat(at("dirlink/secret.txt")).await));
    assert!(denied(s.list_all(at("dirlink")).await));
    // Writes through a link are refused too.
    assert!(denied(
        s.write(
            at("dirlink/planted.txt"),
            b"x".to_vec(),
            WriteOptions::create_new()
        )
        .await
    ));
    assert!(!w.outside.join("planted.txt").exists());
    // The link itself is still visible and can be inspected (lstat).
    let link = s.stat(at("abs")).await.unwrap();
    assert_eq!(link.kind, atomo_vfs::EntryKind::Symlink);
    assert!(!link.link_to_dir);
    // A link that stays inside is followed.
    assert_eq!(s.read_to_end(at("ok"), 100).await.unwrap(), b"inside");
    // A link into another granted folder is followed.
    w.grant("fs.read", &w.outside);
    assert_eq!(s.read_to_end(at("abs"), 100).await.unwrap(), b"SECRET");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_link_to_a_denylisted_file_inside_the_grant_is_refused() {
    let w = World::new();
    w.grant("fs.read", &w.root);
    fs::write(w.root.join("sub/.npmrc"), b"token").unwrap();
    symlink("sub/.npmrc", w.root.join("innocent.txt"));
    let s = w.scoped();
    assert!(denied(
        s.read_to_end(url(&w.root.join("sub/.npmrc")), 100).await
    ));
    assert!(denied(
        s.read_to_end(url(&w.root.join("innocent.txt")), 100).await
    ));
}

/// A directory swapped for a symlink to the outside, again and again, while
/// confined reads run: no read ever returns the outside content.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_symlink_swapped_in_mid_walk_never_escapes() {
    let w = World::new();
    w.grant("fs.read", &w.root);
    let real = w.root.join("real");
    fs::create_dir(&real).unwrap();
    fs::write(real.join("secret.txt"), b"inside").unwrap();
    let swap = w.root.join("swap");
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flipper = {
        let (stop, real, swap, outside) =
            (stop.clone(), real.clone(), swap.clone(), w.outside.clone());
        std::thread::spawn(move || {
            let tmp_link = swap.with_extension("l");
            let tmp_dir = swap.with_extension("d");
            let mut n = 0u64;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                // Atomically replace `swap` with a symlink to the outside…
                let _ = fs::remove_file(&tmp_link);
                std::os::unix::fs::symlink(&outside, &tmp_link).unwrap();
                fs::rename(&tmp_link, &swap).unwrap_or_else(|_| {
                    let _ = fs::remove_dir_all(&swap);
                });
                // …then with a real directory again.
                let _ = fs::remove_dir_all(&tmp_dir);
                fs::create_dir(&tmp_dir).unwrap();
                fs::copy(real.join("secret.txt"), tmp_dir.join("secret.txt")).unwrap();
                let _ = fs::remove_file(&swap);
                let _ = fs::rename(&tmp_dir, &swap);
                n += 1;
            }
            n
        })
    };
    let s = w.scoped();
    let target = url(&swap.join("secret.txt"));
    let (mut ok, mut refused) = (0, 0);
    let deadline = std::time::Instant::now() + Duration::from_millis(1500);
    while std::time::Instant::now() < deadline {
        match s.read_to_end(&target, 100).await {
            Ok(bytes) => {
                assert_eq!(bytes, b"inside", "a confined read escaped");
                ok += 1;
            }
            Err(_) => refused += 1,
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let flips = flipper.join().unwrap();
    eprintln!("swap race: {ok} reads inside, {refused} refused, {flips} flips");
    assert!(flips > 10 && ok + refused > 10);
}

#[tokio::test(flavor = "multi_thread")]
async fn create_only_grants_never_replace() {
    let w = World::new();
    w.kernel
        .broker()
        .grant_standing(
            &w.who(),
            "fs.create",
            Scope::Tree(url(&w.root)),
            "user",
            false,
        )
        .unwrap();
    let s = w.scoped();
    let new = url(&w.root.join("new.txt"));
    s.write(&new, b"1".to_vec(), WriteOptions::create_new())
        .await
        .unwrap();
    assert!(denied(
        s.write(&new, b"2".to_vec(), WriteOptions::overwrite())
            .await
    ));
    assert!(denied(s.trash(&new).await));
    assert_eq!(fs::read(w.root.join("new.txt")).unwrap(), b"1");
    s.create_dir(url(&w.root.join("d"))).await.unwrap();
    assert!(w.root.join("d").is_dir());
}

/// The VFS conformance kit, every call confined to a principal holding `/`:
/// handle-relative I/O keeps the provider's behaviour (atomic writes,
/// no-clobber renames, deletes, trash) while walking from a root handle.
#[tokio::test(flavor = "multi_thread")]
async fn conformance_under_confinement() {
    let w = World::new();
    for right in ["fs.read", "fs.write"] {
        w.kernel
            .broker()
            .grant_standing(
                &w.who(),
                right,
                Scope::Tree("file:///".into()),
                "user",
                false,
            )
            .unwrap();
    }
    let s = w.scoped();
    let confinement = s.confinement().expect("a plugin is confined");
    let vfs = w.vfs.clone();
    let fixture = move || {
        let dir = tempfile::tempdir().unwrap();
        let path = fs::canonicalize(dir.path()).unwrap();
        Fixture {
            vfs: vfs.clone(),
            root: uri::canonicalize(Url::from_directory_path(&path).unwrap().as_str()).unwrap(),
            touch: Some(Box::new(move |name| {
                fs::write(path.join(name), b"touched").unwrap()
            })),
            guard: Some(Box::new(dir)),
        }
    };
    let options = Options {
        trash: cfg!(target_os = "macos") || std::env::var_os("ATOMO_TEST_TRASH").is_some(),
        ..Options::default()
    };
    let report = atomo_vfs::scoped::confined(confinement, conformance::run(fixture, options)).await;
    eprintln!("passed: {:?}\nskipped: {:?}", report.passed, report.skipped);
}

/// The plugin API (`vfs.stat`, `vfs.list`, `vfs.read`) runs in the caller's
/// scope; `vfs.changed` reaches a plugin only for folders it may read.
#[tokio::test(flavor = "multi_thread")]
async fn plugin_api_and_change_events_follow_the_callers_grants() {
    use atomo_kernel::{CallContext, Caller};
    use serde_json::{json, Value};

    let w = World::new();
    let as_plugin = |sink: Option<atomo_kernel::EventSink>| CallContext {
        sink,
        caller: Caller::Plugin("acme.reader".into()),
    };
    let inside = url(&w.root.join("sub/inside.txt"));
    let err = w
        .kernel
        .call(as_plugin(None), "vfs.read", json!({ "uri": inside }))
        .await
        .unwrap_err();
    assert_eq!(err.code, "permissionDenied");
    w.grant("fs.read", &w.root);
    let r = w
        .kernel
        .call(
            as_plugin(None),
            "vfs.read",
            json!({ "uri": inside, "offset": 2, "length": 3 }),
        )
        .await
        .unwrap();
    assert_eq!(
        (&r["data"], &r["size"], &r["eof"]),
        (&json!("c2lk"), &json!(3.0), &json!(false))
    );
    let stat = w
        .kernel
        .call(as_plugin(None), "vfs.stat", json!({ "uri": inside }))
        .await
        .unwrap();
    assert_eq!(stat["size"].as_f64(), Some(6.0));
    for i in 0..5 {
        fs::write(w.root.join(format!("f{i}")), b"").unwrap();
    }
    let page = w
        .kernel
        .call(
            as_plugin(None),
            "vfs.list",
            json!({ "uri": url(&w.root), "limit": 4 }),
        )
        .await
        .unwrap();
    assert_eq!(
        (page["entries"].as_array().unwrap().len(), &page["next"]),
        (4, &json!(4))
    );
    let page = w
        .kernel
        .call(
            as_plugin(None),
            "vfs.list",
            json!({ "uri": url(&w.root), "cursor": 4 }),
        )
        .await
        .unwrap();
    assert_eq!(page["done"], true);
    assert!(w
        .kernel
        .call(
            as_plugin(None),
            "vfs.list",
            json!({ "uri": url(&w.outside) })
        )
        .await
        .is_err());
    // Raw paths are not URIs.
    assert!(w
        .kernel
        .call(
            as_plugin(None),
            "vfs.stat",
            json!({ "uri": w.root.to_string_lossy() })
        )
        .await
        .is_err());

    // Change events, filtered by grants.
    let got = Arc::new(parking_lot::Mutex::new(Vec::<Value>::new()));
    let sink: atomo_kernel::EventSink = {
        let got = got.clone();
        Arc::new(move |v| got.lock().push(v))
    };
    w.kernel
        .call(
            as_plugin(Some(sink)),
            "events.subscribe",
            json!({ "topics": ["vfs.changed"] }),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    w.vfs
        .write(
            url(&w.outside.join("x")),
            b"1".to_vec(),
            WriteOptions::create_new(),
        )
        .await
        .unwrap();
    w.vfs
        .write(
            url(&w.root.join("y")),
            b"1".to_vec(),
            WriteOptions::create_new(),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    let dirs: Vec<String> = got
        .lock()
        .iter()
        .flat_map(|m| {
            m["event"]["payload"]["changes"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|c| c["uri"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(dirs, [url(&w.root)], "only the granted folder's changes");
}
