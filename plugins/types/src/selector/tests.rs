use atomo_kernel::Tier;

use super::*;
use crate::Types;
use serde_json::json;

fn sel(v: serde_json::Value) -> Selector {
    Selector::from_value(&v).unwrap()
}

fn file(name: &str) -> ResourceInfo<'_> {
    ResourceInfo::new(name, EntryKind::File).scheme("file")
}

#[test]
fn parses_every_field() {
    let s = sel(json!({
        "match": "all", "schemes": ["file", "sftp"], "kinds": ["file"],
        "mimeTypes": ["image/*", "application/pdf"], "extensions": ["cr3", "nef"],
        "filenames": ["Dockerfile", "Makefile"], "globs": ["**/*.log"],
        "magic": [{ "offset": 0, "hex": "FF0A" }], "providerCaps": ["random-access"],
        "maxSize": 2147483648u64
    }));
    assert_eq!(s.match_mode, MatchMode::All);
    assert_eq!(s.kinds, [EntryKind::File]);
    assert_eq!(s.max_size, Some(2147483648));
    let back: Selector = serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
    assert_eq!(back, s);
    assert!(Selector::from_value(&json!({ "mimeType": ["x"] })).is_err());
    assert!(Selector::from_value(&json!({ "magic": [{ "hex": "F" }] })).is_err());
    assert!(Selector::from_value(&json!({ "globs": ["a[" ] })).is_err());
}

#[test]
fn specificity_order() {
    let types = Types::builtin();
    let s = sel(json!({
        "filenames": ["Makefile"], "extensions": ["rs"], "mimeTypes": ["image/png", "text/*"],
        "magic": [{ "offset": 0, "hex": "CAFE" }], "globs": ["*.log"]
    }));
    let t = &types;
    assert_eq!(
        s.specificity(&file("makefile").types(t)),
        Some(Specificity::Filename)
    );
    assert_eq!(
        s.specificity(&file("main.RS").types(t)),
        Some(Specificity::Extension)
    );
    assert_eq!(
        s.specificity(&file("a.png").types(t)),
        Some(Specificity::FullMime)
    );
    assert_eq!(
        s.specificity(&file("blob").prefix(b"\xca\xfe\xba\xbe")),
        Some(Specificity::Magic)
    );
    assert_eq!(
        s.specificity(&file("notes.txt").types(t)),
        Some(Specificity::MimeWildcard)
    );
    assert_eq!(
        s.specificity(&file("x.log").mime("application/x-whatever")),
        Some(Specificity::Glob)
    );
    assert_eq!(s.specificity(&file("x.bin")), None);
    assert_eq!(s.specificity(&file(".rs")), None);
    assert_eq!(
        sel(json!({})).specificity(&file("x")),
        Some(Specificity::CatchAll)
    );
    assert_eq!(
        sel(json!({ "mimeTypes": ["*/*"] })).specificity(&file("x")),
        Some(Specificity::CatchAll)
    );
}

#[test]
fn parent_chain_and_aliases() {
    let types = Types::builtin();
    let plain = sel(json!({ "mimeTypes": ["text/plain"] }));
    let r = file("lib.rs").types(&types);
    assert_eq!(plain.specificity(&r), Some(Specificity::MimeWildcard));
    let rust = sel(json!({ "mimeTypes": ["text/x-rust"] }));
    assert_eq!(rust.specificity(&r), Some(Specificity::FullMime));
    let alias = sel(json!({ "mimeTypes": ["image/x-icon"] }));
    assert_eq!(
        alias.specificity(&file("f.ico").types(&types)),
        Some(Specificity::FullMime)
    );
    // Without the Types service only direct matches count.
    assert_eq!(plain.specificity(&file("lib.rs").mime("text/x-rust")), None);
}

#[test]
fn constraints() {
    let s = sel(
        json!({ "schemes": ["file"], "kinds": ["file"], "providerCaps": ["random-access"], "maxSize": 10 }),
    );
    let caps = vec!["random-access".to_string()];
    let ok = file("a").provider_caps(&caps).size(10);
    assert!(s.matches(&ok));
    assert!(!s.matches(&ok.size(11)));
    assert!(!s.matches(&ok.scheme("sftp")));
    assert!(!s.matches(&file("a").size(1)));
    assert!(!s.matches(
        &ResourceInfo::new("d", EntryKind::Directory)
            .scheme("file")
            .provider_caps(&caps)
    ));
    assert!(s.matches(&file("a").provider_caps(&caps))); // unknown size passes
}

#[test]
fn globs_by_name_and_path() {
    let s = sel(json!({ "globs": ["**/logs/*.log", "Dockerfile.*"] }));
    assert!(s.matches(&file("x.log").path("/var/logs/x.log")));
    assert!(!s.matches(&file("x.log").path("/var/x.log")));
    assert!(s.matches(&file("dockerfile.dev")));
}

#[test]
fn multi_selection() {
    let all = sel(json!({ "extensions": ["png"], "mimeTypes": ["image/*"] }));
    let types = Types::builtin();
    let items = [file("a.png").types(&types), file("b.jpg").types(&types)];
    assert_eq!(
        all.selection_specificity(&items),
        Some(Specificity::MimeWildcard)
    );
    let mixed = [file("a.png").types(&types), file("b.txt").types(&types)];
    assert!(!all.matches_all(&mixed));
    let any = sel(json!({ "match": "any", "extensions": ["png"] }));
    assert_eq!(
        any.selection_specificity(&mixed),
        Some(Specificity::Extension)
    );
    assert!(!any.matches_all(&[]));
}

fn cand(id: &str, s: serde_json::Value, priority: Priority, tier: Tier) -> Candidate<()> {
    Candidate {
        id: id.into(),
        selector: sel(s),
        priority,
        tier,
        value: (),
    }
}

#[test]
fn ranking() {
    let types = Types::builtin();
    let cands = vec![
        cand("catch", json!({}), Priority::Default, Tier::Core),
        cand(
            "img",
            json!({ "mimeTypes": ["image/*"] }),
            Priority::Default,
            Tier::Core,
        ),
        cand(
            "png-opt",
            json!({ "extensions": ["png"] }),
            Priority::Option,
            Tier::Core,
        ),
        cand(
            "png-comm",
            json!({ "extensions": ["png"] }),
            Priority::Default,
            Tier::Community,
        ),
        cand(
            "png-core",
            json!({ "extensions": ["png"] }),
            Priority::Default,
            Tier::Core,
        ),
        cand(
            "pdf",
            json!({ "extensions": ["pdf"] }),
            Priority::Default,
            Tier::Core,
        ),
    ];
    let item = file("a.png").types(&types);
    let ids = |r: Vec<Ranked<Candidate<()>>>| {
        r.iter().map(|r| r.candidate.id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(
        ids(rank(&cands, &item, &Associations::default())),
        ["png-core", "png-comm", "png-opt", "img", "catch"]
    );
    // A user association wins, and is honored even when the selector wouldn't match.
    let assoc = Associations::new([("*.png", "pdf")]);
    let ranked = rank(&cands, &item, &assoc);
    assert_eq!(ranked[0].candidate.id, "pdf");
    assert!(ranked[0].associated && ranked[0].specificity.is_none());
    assert_eq!(ranked.len(), 6);
    // Contribution order breaks full ties.
    let twins = vec![
        cand("first", json!({}), Priority::Default, Tier::Core),
        cand("second", json!({}), Priority::Default, Tier::Core),
    ];
    assert_eq!(
        ids(rank(&twins, &item, &Associations::default())),
        ["first", "second"]
    );
}

#[test]
fn association_precedence() {
    let a = Associations::new([
        ("*", "any"),
        ("*.md", "md"),
        ("README.md", "readme"),
        ("**/docs/*.md", "docs"),
    ]);
    assert_eq!(a.lookup(&file("README.md")), Some("readme"));
    assert_eq!(a.lookup(&file("x.md").path("/p/docs/x.md")), Some("docs"));
    assert_eq!(a.lookup(&file("x.md").path("/p/x.md")), Some("md"));
    assert_eq!(a.lookup(&file("x.txt")), Some("any"));
    let sel_items = [file("a.md"), file("b.txt")];
    assert_eq!(a.lookup_all(&sel_items), None);
    let bad = Associations::from_value(Some(&json!({ "a[": "x", "*.y": 3 })));
    assert_eq!(bad.errors().len(), 1);
    assert!(bad.is_empty());
}
