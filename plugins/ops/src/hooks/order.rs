//! Execution order of hooks.

use std::collections::{BTreeMap, BTreeSet};

use super::{HookOrder, HookSpec};

/// Execution order: bucket, then `before`/`after` (Kahn), then ID. Cycles
/// fall back to ID order for the hooks involved.
pub(super) fn order(specs: &[HookSpec]) -> Vec<String> {
    let mut out = Vec::new();
    for bucket in [HookOrder::Pre, HookOrder::Normal, HookOrder::Post] {
        let ids: BTreeSet<&str> = specs
            .iter()
            .filter(|s| s.order == bucket)
            .map(|s| s.id.as_str())
            .collect();
        // edges: a → b means a runs before b.
        let mut preds: BTreeMap<&str, BTreeSet<&str>> =
            ids.iter().map(|i| (*i, BTreeSet::new())).collect();
        for s in specs.iter().filter(|s| s.order == bucket) {
            for b in &s.before {
                if let Some(p) = preds.get_mut(b.as_str()) {
                    p.insert(s.id.as_str());
                }
            }
            for a in &s.after {
                if ids.contains(a.as_str()) {
                    preds.get_mut(s.id.as_str()).unwrap().insert(a.as_str());
                }
            }
        }
        let mut done: BTreeSet<&str> = BTreeSet::new();
        while done.len() < ids.len() {
            let next = ids
                .iter()
                .find(|i| !done.contains(*i) && preds[*i].iter().all(|p| done.contains(p)))
                // A cycle: take the smallest remaining ID.
                .or_else(|| ids.iter().find(|i| !done.contains(*i)))
                .copied()
                .unwrap();
            done.insert(next);
            out.push(next.to_owned());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_order_is_bucket_then_constraints_then_id() {
        let spec = |id: &str, order: HookOrder, before: &[&str], after: &[&str]| HookSpec {
            order,
            before: before.iter().map(|s| s.to_string()).collect(),
            after: after.iter().map(|s| s.to_string()).collect(),
            ..HookSpec::new(id, "p")
        };
        let specs = [
            spec("z.post", HookOrder::Post, &[], &[]),
            spec("b", HookOrder::Normal, &[], &[]),
            spec("c", HookOrder::Normal, &["b"], &[]),
            spec("a", HookOrder::Normal, &[], &["d"]),
            spec("d", HookOrder::Normal, &[], &[]),
            spec("y.pre", HookOrder::Pre, &[], &["z.post"]), // cross-bucket: ignored
            // A cycle falls back to ID order.
            spec("q1", HookOrder::Post, &["q2"], &[]),
            spec("q2", HookOrder::Post, &["q1"], &[]),
        ];
        assert_eq!(
            order(&specs),
            ["y.pre", "c", "b", "d", "a", "z.post", "q1", "q2"]
        );
    }
}
