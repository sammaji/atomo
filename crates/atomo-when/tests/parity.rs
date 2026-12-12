//! Runs the shared parity table (`cases.json`) against the native engine, through
//! both context representations. `packages/when` runs the same table against
//! the WASM build.

use atomo_when::{compile, context_from_json};
use serde_json::{Map, Value as J};

fn table() -> J {
    serde_json::from_str(include_str!("cases.json")).expect("cases.json")
}

#[test]
fn eval_cases() {
    let t = table();
    let default_ctx = t["context"].as_object().unwrap();
    let mut failures = Vec::new();
    for case in t["eval"].as_array().unwrap() {
        let expr = case["expr"].as_str().unwrap();
        let expected = case["expected"].as_bool().unwrap();
        let json: &Map<String, J> = case
            .get("ctx")
            .map(|c| c.as_object().unwrap())
            .unwrap_or(default_ctx);
        let owned = context_from_json(json);
        let prog = match compile(expr) {
            Ok(p) => p,
            Err(e) => {
                failures.push(format!("{expr:?}: compile error {e}"));
                continue;
            }
        };
        let (a, b) = (prog.eval(&owned), prog.eval(json));
        if a != expected || b != expected {
            failures.push(format!("{expr:?}: expected {expected}, map={a} json={b}"));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn error_cases() {
    let t = table();
    let mut failures = Vec::new();
    for case in t["errors"].as_array().unwrap() {
        let expr = case["expr"].as_str().unwrap();
        let position = case["position"].as_u64().unwrap() as usize;
        match compile(expr) {
            Ok(_) => failures.push(format!("{expr:?}: compiled, expected error at {position}")),
            Err(e) if e.position != position => failures.push(format!(
                "{expr:?}: error at {}, expected {position} ({})",
                e.position, e.message
            )),
            Err(_) => {}
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
