//! Live listings: changes on disk (and through the router) reach the view.

use std::collections::HashMap;
use std::fs;
use std::time::Duration;

use atomo_fs_local::LocalProvider;
use atomo_fs_memory::MemFs;
use atomo_vfs::{Url, WriteOptions};

use super::*;

fn spec_all() -> ListingSpec {
    ListingSpec {
        show_hidden: true,
        ..Default::default()
    }
}

impl Harness {
    /// Wait for a `Reset` whose inline rows satisfy `pred`; returns its
    /// `loaded` count and rows.
    fn reset_where(&self, what: &str, pred: impl Fn(&[Row]) -> bool) -> (u32, Vec<Row>) {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let ev = self
                .events
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
            if let ListingEvent::Reset {
                rows: Some(rows),
                loaded,
                ..
            } = ev
            {
                if pred(&rows) {
                    return (loaded, rows);
                }
            }
        }
    }

    fn drain(&self) -> Vec<ListingEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.events.recv_timeout(Duration::from_millis(300)) {
            out.push(ev);
        }
        out
    }
}

fn ids(rows: &[Row]) -> HashMap<String, u32> {
    rows.iter().map(|r| (r.name.clone(), r.id)).collect()
}

fn has(rows: &[Row], name: &str) -> bool {
    rows.iter().any(|r| r.name == name)
}

#[tokio::test(flavor = "multi_thread")]
async fn local_changes_show_up_with_stable_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for n in ["a.txt", "b.txt", "keep.txt"] {
        fs::write(dir.join(n), n).unwrap();
    }
    let vfs = Arc::new(Vfs::new());
    vfs.register(Arc::new(LocalProvider::new()));
    let h = harness_with(vfs.clone(), Strategy::Keys);
    let uri = Url::from_directory_path(dir).unwrap();
    let id = h.open(uri.as_str(), spec_all());
    h.until_complete();
    let before = ids(&h.all_rows(id));
    assert_eq!(before.len(), 3);
    assert_eq!(vfs.watched_dirs(), 1);
    // FSEvents streams need a moment to start.
    tokio::time::sleep(Duration::from_millis(300)).await;

    fs::write(dir.join("c.txt"), "c").unwrap();
    let (_, rows) = h.reset_where("create", |r| has(r, "c.txt"));
    let after = ids(&rows);
    for n in ["a.txt", "b.txt", "keep.txt"] {
        assert_eq!(after[n], before[n], "{n} kept its id");
    }

    fs::remove_file(dir.join("b.txt")).unwrap();
    let (_, rows) = h.reset_where("delete", |r| !has(r, "b.txt"));
    assert_eq!(ids(&rows)["keep.txt"], before["keep.txt"]);

    fs::rename(dir.join("a.txt"), dir.join("z.txt")).unwrap();
    let (_, rows) = h.reset_where("rename", |r| has(r, "z.txt") && !has(r, "a.txt"));
    assert_eq!(
        rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["c.txt", "keep.txt", "z.txt"]
    );

    // A modification keeps the row's id and updates it in place.
    let c_id = ids(&rows)["c.txt"];
    fs::write(dir.join("c.txt"), "longer content").unwrap();
    let (_, rows) = h.reset_where("modify", |r| {
        r.iter().any(|r| r.name == "c.txt" && r.size == 14.0)
    });
    assert_eq!(ids(&rows)["c.txt"], c_id);

    // `rows` (the binary path) agrees with the inline rows.
    assert_eq!(h.all_rows(id), rows);

    h.listings.close(CloseParams { listing_id: id }).unwrap();
    assert_eq!(vfs.watched_dirs(), 0, "close releases the watch");
}

#[tokio::test(flavor = "multi_thread")]
async fn router_mutations_refresh_listings() {
    let mem = MemFs::new();
    mem.seed_file("/d/one", "1");
    let vfs = Arc::new(Vfs::new());
    vfs.register(Arc::new(mem.clone()));
    let h = harness_with(vfs.clone(), Strategy::Keys);
    let id = h.open("mem:///d/", spec_all());
    h.until_complete();

    vfs.write("mem:///d/two", b"2".to_vec(), WriteOptions::create_new())
        .await
        .unwrap();
    vfs.rename("mem:///d/one", "mem:///d/uno", false)
        .await
        .unwrap();
    let (_, rows) = h.reset_where("router changes", |r| {
        has(r, "two") && has(r, "uno") && !has(r, "one")
    });
    assert_eq!(rows.len(), 2);

    // Reveal-after-create and the full entry.
    let found = h
        .listings
        .index_of(IndexOfParams {
            listing_id: id,
            name: "uno".into(),
        })
        .await
        .unwrap();
    assert_eq!(found.index, Some(1));
    let at = h
        .listings
        .entry_at(EntryAtParams {
            listing_id: id,
            index: 1,
        })
        .unwrap();
    assert_eq!(
        (at.entry.name.as_str(), at.entry.uri.as_str()),
        ("uno", "mem:///d/uno")
    );
    assert_eq!(at.id, rows[1].id);
    assert!(h
        .listings
        .entry_at(EntryAtParams {
            listing_id: id,
            index: 2
        })
        .is_err());
    let missing = h
        .listings
        .index_of(IndexOfParams {
            listing_id: id,
            name: "nope".into(),
        })
        .await
        .unwrap();
    assert_eq!(missing.index, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn change_storms_coalesce_into_a_relist() {
    let mem = MemFs::new();
    for i in 0..10 {
        mem.seed_file(&format!("/d/old {i}"), "x");
    }
    let vfs = Arc::new(Vfs::new());
    vfs.register(Arc::new(mem.clone()));
    let h = harness_with(vfs, Strategy::Keys);
    let id = h.open("mem:///d", spec_all());
    h.until_complete();
    let before = ids(&h.all_rows(id));

    // An `npm install`: thousands of files appear in a burst.
    let n = STORM_THRESHOLD * 5;
    for i in 0..n {
        mem.seed_file(&format!("/d/new {i}"), "y");
    }
    let events = h.drain();
    let resets = events
        .iter()
        .filter(|e| matches!(e, ListingEvent::Reset { .. }))
        .count();
    assert!(resets <= 4, "{resets} resets for one storm");
    let rows = h.all_rows(id);
    assert_eq!(rows.len(), n + 10);
    let after = ids(&rows);
    for (name, id) in before {
        assert_eq!(after[&name], id, "{name} kept its id through the re-list");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_and_filtered_rows_follow_the_spec() {
    let mem = MemFs::new();
    mem.seed_dir("/d");
    let vfs = Arc::new(Vfs::new());
    vfs.register(Arc::new(mem.clone()));
    let h = harness_with(vfs, Strategy::Keys);
    let id = h.open("mem:///d", ListingSpec::default());
    h.until_complete();
    mem.seed_file("/d/.hidden", "x");
    mem.seed_file("/d/shown", "x");
    let (loaded, rows) = h.reset_where("shown", |r| has(r, "shown"));
    assert!(!has(&rows, ".hidden"));
    assert_eq!(loaded, 2, "hidden entries are loaded, just not shown");
    h.listings
        .set_spec(SetSpecParams {
            listing_id: id,
            spec: spec_all(),
        })
        .await
        .unwrap();
    h.next_reset();
    assert_eq!(h.all_rows(id).len(), 2);
    mem.seed_file("/d/shown", "changed!");
    let _ = h.reset_where("update", |r| {
        r.iter().any(|r| r.name == "shown" && r.size == 8.0)
    });
}
