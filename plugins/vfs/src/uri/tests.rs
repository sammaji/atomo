use super::*;

fn c(s: &str) -> String {
    canonicalize(s).unwrap().to_string()
}

#[test]
fn canonical_paths() {
    assert_eq!(c("file:///Users/me/"), "file:///Users/me");
    assert_eq!(c("file://localhost/a//b/./c/../d#frag"), "file:///a/b/d");
    assert_eq!(c("file:///a/%2e%2E/b"), "file:///b");
    assert_eq!(c("file:///../../etc"), "file:///etc");
    assert_eq!(c("file:///"), "file:///");
    assert_eq!(c("file:///a/%7e%7E~"), "file:///a/~~~");
    assert_eq!(c("file:///caf%c3%a9"), "file:///caf%C3%A9");
    assert_eq!(c("file:///café"), "file:///caf%C3%A9");
    assert_eq!(c("file:///a%20b/c!d"), "file:///a%20b/c%21d");
    assert_eq!(c("mem:/a/b/"), "mem:///a/b");
    assert_eq!(c("MEM:///a"), "mem:///a");
    assert_eq!(c("synthetic:?count=5"), "synthetic:?count=5");
    assert_eq!(c("sftp://me@Host:22/home/me/"), "sftp://me@Host:22/home/me");
    assert!(matches!(
        canonicalize("not a uri"),
        Err(VfsError::InvalidUri(_))
    ));
}

#[test]
fn windows_drive_roots() {
    assert_eq!(c("file:///C:/"), "file:///C:/");
    assert_eq!(c("file:///C:"), "file:///C:/");
    assert_eq!(c("file:///C:/Users/../.."), "file:///C:/");
    let u = canonicalize("file:///C:/Users").unwrap();
    assert_eq!(parent(&u).unwrap().as_str(), "file:///C:/");
    assert_eq!(parent(&parent(&u).unwrap()), None);
    let crumbs = segments(&u);
    assert_eq!(
        crumbs.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
        ["C:", "Users"]
    );
    assert_eq!(crumbs[0].uri.as_str(), "file:///C:/");
}

#[test]
fn navigation() {
    let u = canonicalize("file:///a/b%20c").unwrap();
    assert_eq!(parent(&u).unwrap().as_str(), "file:///a");
    assert_eq!(
        parent(&canonicalize("file:///a").unwrap())
            .unwrap()
            .as_str(),
        "file:///"
    );
    assert_eq!(parent(&canonicalize("file:///").unwrap()), None);
    assert_eq!(parent(&canonicalize("synthetic:?count=1").unwrap()), None);
    assert_eq!(file_name(&u).as_deref(), Some("b c"));
    assert_eq!(file_name(&canonicalize("file:///").unwrap()), None);

    let j = join(&u, "x!y #?.txt").unwrap();
    assert_eq!(j.as_str(), "file:///a/b%20c/x%21y%20%23%3F.txt");
    assert_eq!(file_name(&j).as_deref(), Some("x!y #?.txt"));
    assert_eq!(
        canonicalize(j.as_str()).unwrap(),
        j,
        "join yields canonical URIs"
    );
    let root = canonicalize("file:///").unwrap();
    assert_eq!(join(&root, "tmp").unwrap().as_str(), "file:///tmp");
    for bad in ["", ".", "..", "a/b", "a\\b", "a\0b"] {
        assert!(
            matches!(join(&u, bad), Err(VfsError::InvalidName(_))),
            "{bad:?}"
        );
    }

    let crumbs = segments(&canonicalize("sftp://me@host/home/me").unwrap());
    assert_eq!(
        crumbs
            .iter()
            .map(|s| (s.label.as_str(), s.uri.as_str()))
            .collect::<Vec<_>>(),
        [
            ("host", "sftp://me@host/"),
            ("home", "sftp://me@host/home"),
            ("me", "sftp://me@host/home/me")
        ]
    );
    let crumbs = segments(&canonicalize("file:///").unwrap());
    assert_eq!(crumbs.len(), 1);
    assert_eq!(crumbs[0].label, "/");
}

#[test]
fn containers() {
    let u = canonicalize("zip:file:///a/b.zip!/docs/./x/../readme.md#f").unwrap();
    assert_eq!(u.as_str(), "zip:file:///a/b.zip!/docs/readme.md");
    let parts = split_container(&u).unwrap();
    assert_eq!(
        parts,
        ContainerUri {
            scheme: "zip",
            outer: "file:///a/b.zip",
            inner: "/docs/readme.md"
        }
    );
    assert_eq!(c("zip:file:///a/b.zip!/"), "zip:file:///a/b.zip!/");
    assert_eq!(
        c("zip:file:///a/b.zip!/../../.."),
        "zip:file:///a/b.zip!/",
        "inner .. clamps"
    );
    assert_eq!(c("zip:file:///a/./b.zip!/d/"), "zip:file:///a/b.zip!/d");

    let docs = parent(&u).unwrap();
    assert_eq!(docs.as_str(), "zip:file:///a/b.zip!/docs");
    let root = parent(&docs).unwrap();
    assert_eq!(root.as_str(), "zip:file:///a/b.zip!/");
    assert_eq!(
        parent(&root).unwrap().as_str(),
        "file:///a",
        "leaving the container"
    );
    assert_eq!(file_name(&root).as_deref(), Some("b.zip"));
    assert_eq!(
        join(&root, "n m").unwrap().as_str(),
        "zip:file:///a/b.zip!/n%20m"
    );

    // Nesting: split on the last `!/`.
    let nested = canonicalize("tar:zip:file:///x.zip!/y.tar!/z.txt").unwrap();
    let outer = split_container(&nested).unwrap();
    assert_eq!(
        (outer.scheme, outer.outer, outer.inner),
        ("tar", "zip:file:///x.zip!/y.tar", "/z.txt")
    );
    let outer_url = Url::parse(outer.outer).unwrap();
    let inner = split_container(&outer_url).unwrap();
    assert_eq!((inner.outer, inner.inner), ("file:///x.zip", "/y.tar"));
    assert_eq!(
        container_uri("zip", &Url::parse("file:///x.zip").unwrap(), "/a b/../c")
            .unwrap()
            .as_str(),
        "zip:file:///x.zip!/c"
    );

    let crumbs = segments(&u);
    assert_eq!(
        crumbs
            .iter()
            .map(|s| (s.label.as_str(), s.uri.as_str()))
            .collect::<Vec<_>>(),
        [
            ("/", "file:///"),
            ("a", "file:///a"),
            ("b.zip", "zip:file:///a/b.zip!/"),
            ("docs", "zip:file:///a/b.zip!/docs"),
            ("readme.md", "zip:file:///a/b.zip!/docs/readme.md"),
        ]
    );

    // Nested containers: every archive is a folder crumb; up from an
    // inner root lands in the outer archive's folder.
    let nested = canonicalize("zip:zip:file:///a.zip!/inner.zip!/x").unwrap();
    assert_eq!(
        segments(&nested)
            .iter()
            .map(|s| (s.label.as_str(), s.uri.as_str()))
            .collect::<Vec<_>>(),
        [
            ("/", "file:///"),
            ("a.zip", "zip:file:///a.zip!/"),
            ("inner.zip", "zip:zip:file:///a.zip!/inner.zip!/"),
            ("x", "zip:zip:file:///a.zip!/inner.zip!/x"),
        ]
    );
    let inner_root = canonicalize("zip:zip:file:///a.zip!/inner.zip!/").unwrap();
    assert_eq!(parent(&inner_root).unwrap().as_str(), "zip:file:///a.zip!/");
    assert_eq!(
        parent(&canonicalize("zip:file:///a/b.zip!/").unwrap())
            .unwrap()
            .as_str(),
        "file:///a"
    );

    // A `!` inside a name is encoded, so it never looks like a separator.
    assert!(split_container(&canonicalize("file:///a!/b").unwrap()).is_none());
    assert!(split_container(&canonicalize("synthetic:?count=1").unwrap()).is_none());
}

#[test]
fn keys_fold_normalization_and_case() {
    let nfc = canonicalize("file:///caf\u{e9}").unwrap();
    let nfd = canonicalize("file:///cafe\u{301}").unwrap();
    assert_ne!(nfc, nfd, "bytes are preserved");
    assert_eq!(key(&nfc, false), key(&nfd, false));
    let upper = canonicalize("file:///CAF\u{c9}").unwrap();
    assert_ne!(key(&nfc, false), key(&upper, false));
    assert_eq!(key(&nfc, true), key(&upper, true));
}

#[test]
fn name_rules() {
    for ok in [
        "a",
        ".hidden",
        "日本語",
        "a b.txt",
        "..a",
        "con",
        "aux.c",
        "a:b",
        "trailing.",
    ] {
        assert!(check_name(ok, NameRules::Portable).is_ok(), "{ok}");
    }
    for bad in [
        "", ".", "..", "a/b", "a\\b", "a\0b", "a\nb", "\u{7f}", "\u{9b}",
    ] {
        assert!(check_name(bad, NameRules::Portable).is_err(), "{bad:?}");
        assert!(check_name(bad, NameRules::Windows).is_err(), "{bad:?}");
    }
    for bad in [
        "CON",
        "con",
        "nul.txt",
        "Aux.tar.gz",
        "COM1",
        "lpt9.log",
        "COM¹",
        "con .txt",
        "a:b",
        "a?",
        "a*",
        "a<b",
        "a|b",
        "trailing.",
        "trailing ",
        "conin$",
    ] {
        assert!(check_name(bad, NameRules::Windows).is_err(), "{bad:?}");
    }
    for ok in [
        "COM0", "COM10", "console", "nul_", "LPT", "a.con", ".con", "a日", "日本",
    ] {
        assert!(check_name(ok, NameRules::Windows).is_ok(), "{ok}");
    }
}
