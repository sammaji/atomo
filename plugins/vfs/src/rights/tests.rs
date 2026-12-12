use std::path::{Path, PathBuf};

use super::*;

fn rights() -> FsRights {
    let vfs = Arc::new(Vfs::new());
    FsRights::new(
        vfs,
        Denylist::new(
            Some(Path::new("/home/me")),
            &[PathBuf::from("/opt/atomo-data")],
        ),
    )
}

#[test]
fn trees_and_containers() {
    let r = rights();
    let t = Scope::Tree("file:///home/me/Photos".into());
    assert!(r.covers(FS_READ, &t, "file:///home/me/Photos"));
    assert!(r.covers(FS_READ, &t, "file:///home/me/Photos/a/b.jpg"));
    assert!(!r.covers(FS_READ, &t, "file:///home/me/PhotosX"));
    assert!(!r.covers(FS_READ, &t, "file:///home/me"));
    assert!(r.covers(FS_READ, &t, "zip:file:///home/me/Photos/a.zip!/x/y"));
    assert!(!r.covers(FS_READ, &t, "zip:file:///tmp/a.zip!/x"));
    let root = Scope::Tree("file:///".into());
    assert!(r.covers(FS_READ, &root, "file:///etc/hosts"));
}

#[test]
fn globs_skip_hidden_files_unless_named() {
    let r = rights();
    let g = Scope::Pattern("/home/me/**".into());
    assert!(r.covers(FS_READ, &g, "file:///home/me/notes/a.md"));
    assert!(!r.covers(FS_READ, &g, "file:///home/me/.ssh/id_rsa"));
    assert!(!r.covers(FS_READ, &g, "file:///home/me/proj/.git/config"));
    let star = Scope::Pattern("/home/me/*".into());
    assert!(r.covers(FS_READ, &star, "file:///home/me/a.txt"));
    assert!(!r.covers(FS_READ, &star, "file:///home/me/sub/a.txt"));
    let git = Scope::Pattern("/home/me/**/.git/**".into());
    assert!(r.covers(FS_READ, &git, "file:///home/me/p/.git/HEAD"));
    let md = Scope::Pattern("/home/me/Docs/**/*.md".into());
    assert!(r.covers(FS_READ, &md, "file:///home/me/Docs/x/y.md"));
    assert!(!r.covers(FS_READ, &md, "file:///home/me/Docs/x/y.txt"));
    // Plain paths are trees.
    let p = Scope::Pattern("/srv/data".into());
    assert!(r.covers(FS_READ, &p, "file:///srv/data/x"));
    assert_eq!(r.scope_root(&md).unwrap().as_str(), "file:///home/me/Docs");
}

#[test]
fn denylist() {
    let r = rights();
    let s = |right, u| r.sensitive(right, u);
    assert!(s(FS_READ, "file:///home/me/.ssh/id_rsa").is_some());
    assert!(s(FS_READ, "file:///home/me/.aws").is_some());
    assert!(s(FS_READ, "file:///home/me/code/.npmrc").is_some());
    assert!(s(FS_READ, "file:///home/me/.zsh_history").is_some());
    assert!(s(FS_READ, "file:///home/me/notes.txt").is_none());
    // Persistence points: write only.
    assert!(s(FS_READ, "file:///home/me/.zshrc").is_none());
    assert!(s(FS_WRITE, "file:///home/me/.zshrc").is_some());
    assert!(s(FS_CREATE, "file:///home/me/p/.git/hooks/pre-commit").is_some());
    assert!(s(FS_CREATE, "file:///home/me/p/.vscode/tasks.json").is_some());
    assert!(s(FS_WRITE, "file:///opt/atomo-data/kernel.db").is_some());
    // Moving an ancestor would carry a protected folder away.
    assert!(s(FS_WRITE, "file:///home/me").is_some());
    assert!(s(FS_WRITE, "file:///home").is_some());
    assert!(s(FS_CREATE, "file:///home/me/new.txt").is_none());
    assert!(s(FS_WRITE, "file:///home/me/Documents").is_none());
    // Inside a container held in a protected folder.
    assert!(s(FS_READ, "zip:file:///home/me/.ssh/keys.zip!/a").is_some());
    // Name rules hold on any provider, and inside archives.
    assert!(s(FS_READ, "sftp://me@host/home/me/proj/.npmrc").is_some());
    assert!(s(FS_CREATE, "mem:///p/.git/hooks/post-merge").is_some());
    assert!(s(FS_READ, "mem:///p/.git/hooks/post-merge").is_none());
    assert!(s(FS_READ, "mem:///p/notes.txt").is_none());
}

#[test]
fn intents() {
    let r = rights();
    let i = r.intent("selection:create-siblings", "file:///a/b/c.txt");
    assert_eq!(
        i,
        vec![
            (FS_READ, Scope::Tree("file:///a/b/c.txt".into())),
            (FS_CREATE, Scope::Tree("file:///a/b".into()))
        ]
    );
    assert!(r.implies(FS_WRITE, FS_CREATE) && !r.implies(FS_CREATE, FS_WRITE));
    assert!(r.intent("mount:sftp", "file:///a").is_empty());
    let here = Scope::Tree("file:///home/me/proj".into());
    assert_eq!(
        r.intent("location:read", "file:///home/me/proj/"),
        vec![(FS_READ, here.clone())]
    );
    assert_eq!(
        r.intent("location:write", "file:///home/me/proj"),
        vec![(FS_READ, here.clone()), (FS_WRITE, here)]
    );
}
