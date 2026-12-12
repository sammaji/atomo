use std::collections::HashMap;
use std::time::Instant;

use super::*;

fn ctx(pairs: &[(&str, Value)]) -> HashMap<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

#[test]
fn keys_are_deduplicated_in_first_use_order() {
    let p = compile("b.x && a || !b.x && c in ['q'] && 'q' in d").unwrap();
    assert_eq!(p.keys(), ["b.x", "a", "c", "d"]);
    assert_eq!(
        compile("true && 'x' == 'x'").unwrap().keys(),
        [] as [String; 0]
    );
}

#[test]
fn source_is_kept() {
    let src = "  a == 'b' ";
    assert_eq!(compile(src).unwrap().source(), src);
}

#[test]
fn error_display_and_messages() {
    let e = compile("(a").unwrap_err();
    assert_eq!(e.to_string(), "expected ')', found end of input at 2");
    let e = compile("'abc").unwrap_err();
    assert_eq!(e.message, "unterminated string");
    let e = compile("a =~ /(/").unwrap_err();
    assert!(e.message.starts_with("invalid regex"), "{}", e.message);
}

#[test]
fn short_circuit_skips_rhs() {
    // Observable through a context that counts lookups.
    struct Counting(std::cell::Cell<u32>);
    impl Context for Counting {
        fn get(&self, key: &str) -> Option<ValueRef<'_>> {
            self.0.set(self.0.get() + 1);
            (key == "t").then_some(ValueRef::Bool(true))
        }
    }
    let c = Counting(Default::default());
    assert!(compile("t || x || y").unwrap().eval(&c));
    assert_eq!(c.0.get(), 1);
    assert!(!compile("f && x && y").unwrap().eval(&c));
    assert_eq!(c.0.get(), 2);
}

#[test]
fn deep_nesting_falls_back_to_heap_stack() {
    // Right-nested comparisons keep a value per level on the stack.
    let n = 40;
    let src = format!("{}true{}", "(true == ".repeat(n), ")".repeat(n));
    let p = compile(&src).unwrap();
    assert!(p.max_depth > INLINE_STACK);
    assert!(p.eval(&HashMap::<String, Value>::new()));
}

#[test]
fn btreemap_and_ref_contexts() {
    let mut m = BTreeMap::new();
    m.insert("a".to_string(), Value::from(3i64));
    let p = compile("a > 2").unwrap();
    assert!(p.eval(&m));
    assert!(p.eval(&&m));
}

/// A 300-item context menu must open in ≤ 50 ms; evaluating its clauses must
/// be a rounding error of that: < 1 ms optimized (≈0.1 ms on an M1), with a
/// looser bound for unoptimized test builds.
#[test]
fn three_hundred_clauses_under_a_millisecond() {
    let templates = [
        "selection.count >= 1 && pane.location.caps.write && !pane.location.isVirtual",
        "platform.os == 'macos' || config.acme{i}.enabled",
        "pane.viewMode in ['grid', 'gallery'] && selection.commonMimeGroup == 'image'",
        "plugin.p{i}.active && selection.count == 1 && pane.location.path =~ /\\.(jpe?g|png)$/i",
        "'file' in selection.kinds && !(config.p{i}.hidden)",
    ];
    let progs: Vec<Program> = (0..300)
        .map(|i| compile(&templates[i % templates.len()].replace("{i}", &i.to_string())).unwrap())
        .collect();
    let mut c = ctx(&[
        ("selection.count", 1i64.into()),
        ("pane.location.caps.write", true.into()),
        ("pane.location.isVirtual", false.into()),
        ("platform.os", "macos".into()),
        ("pane.viewMode", "grid".into()),
        ("selection.commonMimeGroup", "image".into()),
        ("selection.kinds", vec!["file".to_string()].into()),
        ("pane.location.path", "/a/b/IMG_0001.JPG".into()),
    ]);
    for i in 0..300 {
        c.insert(format!("config.acme{i}.enabled"), (i % 2 == 0).into());
        c.insert(format!("plugin.p{i}.active"), true.into());
    }
    let rounds = 50;
    let start = Instant::now();
    let mut hits = 0;
    for _ in 0..rounds {
        hits += progs.iter().filter(|p| p.eval(&c)).count();
    }
    let per_round = start.elapsed() / rounds;
    assert!(hits > 0);
    eprintln!("300 clauses: {per_round:?} per round");
    let bound_us = if cfg!(debug_assertions) { 5000 } else { 1000 };
    assert!(per_round.as_micros() < bound_us, "{per_round:?}");
}
