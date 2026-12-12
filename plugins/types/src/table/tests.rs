use super::*;

fn def(id: &str, exts: &[&str], mime: &str, kind: TypeKind) -> TypeDefinition {
    TypeDefinition {
        id: id.into(),
        extensions: exts.iter().map(|s| s.to_string()).collect(),
        filenames: vec![],
        globs: vec![],
        mime: mime.into(),
        aliases: vec![],
        parent: None,
        kind,
        description: id.into(),
    }
}

#[test]
fn extension_candidates() {
    let v: Vec<_> = extensions("a.tar.gz").collect();
    assert_eq!(v, ["tar.gz", "gz"]);
    assert_eq!(extensions(".bashrc").count(), 0);
    assert_eq!(extensions(".config.json").collect::<Vec<_>>(), ["json"]);
    assert_eq!(extensions("noext").count(), 0);
    assert_eq!(extensions("trailing.").count(), 0);
}

#[test]
fn later_definitions_win() {
    let t = TypeTable::new([
        def("md", &["md"], "text/markdown", TypeKind::Text),
        def("other", &["md"], "text/x-other", TypeKind::Code),
        def("md", &["markdown"], "text/markdown", TypeKind::Document),
    ]);
    // `other` claimed `md` after the first `md`; the replacement keeps the first's slot.
    assert_eq!(&*t.detect("a.md", false).mime, "text/x-other");
    let info = t.detect("A.MARKDOWN", false);
    assert_eq!(info.kind, TypeKind::Document);
    assert_eq!(info.extension.as_deref(), Some("markdown"));
    assert_eq!(t.definitions().len(), 2);
}

#[test]
fn fallbacks() {
    let t = TypeTable::new([]);
    assert_eq!(&*t.detect("x.png", false).mime, "image/png");
    assert_eq!(t.detect("x.png", false).kind, TypeKind::Image);
    let u = t.detect("x.zzqq", false);
    assert_eq!(&*u.mime, "application/octet-stream");
    assert_eq!(u.extension.as_deref(), Some("zzqq"));
    assert_eq!(&*t.detect("dir.png", true).mime, "inode/directory");
}

#[test]
fn wildcards_and_parents() {
    let mut rust = def("rust", &["rs"], "text/x-rust", TypeKind::Code);
    rust.parent = Some("text/plain".into());
    let mut ico = def("ico", &["ico"], "image/vnd.microsoft.icon", TypeKind::Image);
    ico.aliases = vec!["image/x-icon".into()];
    let t = TypeTable::new([rust, ico]);
    assert!(t.is_subtype("text/x-rust", "text/plain"));
    assert!(t.is_subtype("text/x-rust", "text/*"));
    assert!(t.is_subtype("text/x-rust", "*/*"));
    assert!(!t.is_subtype("text/plain", "text/x-rust"));
    assert!(t.is_subtype("image/x-icon", "image/vnd.microsoft.icon"));
    assert!(t.is_subtype("IMAGE/X-ICON", "image/*"));
    assert!(t.is_subtype("image/svg+xml", "application/xml"));
    assert!(t.is_subtype("text/x-unknown", "text/plain"));
    assert!(!t.is_subtype("image/png", "video/*"));
}
