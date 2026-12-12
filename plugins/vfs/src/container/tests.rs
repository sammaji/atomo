use super::*;

#[test]
fn inner_paths_are_decoded_and_validated() {
    let u = uri::canonicalize("zip:file:///a/b.zip!/docs/caf%C3%A9%20x.md").unwrap();
    let (outer, inner) = inner_path(&u).unwrap();
    assert_eq!(outer.as_str(), "file:///a/b.zip");
    assert_eq!(inner, "/docs/café x.md");
    let root = uri::canonicalize("zip:file:///a/b.zip!/").unwrap();
    assert_eq!(inner_path(&root).unwrap().1, "/");
    // `..` never survives canonicalization; separators inside a segment are refused.
    let up = uri::canonicalize("zip:file:///a/b.zip!/../../etc").unwrap();
    assert_eq!(inner_path(&up).unwrap().1, "/etc");
    let slash = Url::parse("zip:file:///a/b.zip!/a%5Cb").unwrap();
    assert!(matches!(inner_path(&slash), Err(VfsError::InvalidName(_))));
    assert!(inner_path(&uri::canonicalize("file:///a").unwrap()).is_err());
}
