use super::*;

fn file(name: &str, size: u64) -> UsageTree {
    UsageTree::leaf(name, EntryKind::File, size)
}

#[test]
fn prune_sorts_and_groups_small_children() {
    let mut sub = UsageTree::dir("sub");
    sub.absorb(file("big", 900), true);
    sub.absorb(file("tiny", 1), true);
    let mut root = UsageTree::dir("root");
    root.absorb(sub, true);
    root.absorb(file("a", 5_000), true);
    for i in 0..3 {
        root.absorb(file(&format!("s{i}"), 2), true);
    }
    assert_eq!((root.size, root.count), (5_907, 6));

    let url = Url::parse("mem:///root").unwrap();
    let node = root.prune(&url, 0.01);
    let names: Vec<&str> = node.children.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["a", "sub", OTHER]);
    let other = &node.children[2];
    assert_eq!((other.size, other.count), (6.0, 3.0));
    assert_eq!(other.uri, "mem:///root");
    assert_eq!(node.children[1].uri, "mem:///root/sub");
    // A lone small child keeps its name.
    let sub = &node.children[1];
    let names: Vec<&str> = sub.children.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["big", "tiny"]);

    let everything = UsageTree::dir("empty").prune(&url, 0.5);
    assert!(everything.children.is_empty());
}

#[test]
fn absorbing_without_keeping_only_adds_totals() {
    let mut root = UsageTree::dir("r");
    root.absorb(file("x", 10), false);
    assert_eq!((root.size, root.count, root.children.len()), (10, 1, 0));
}
