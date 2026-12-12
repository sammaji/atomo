use std::sync::mpsc;
use std::time::Duration;

use atomo_protocol::rows::decode;
use serde_json::Value;

use std::cmp::Ordering;
use std::sync::Arc;

use atomo_kernel::EventSink;
use atomo_protocol::{
    CloseParams, EntryAtParams, EntryKind, FindParams, IndexOfParams, ListingEvent, ListingSpec,
    OpenParams, Row, SetSpecParams, SortDirection, SortKey,
};
use atomo_vfs::Vfs;

use crate::order::{contains_ci, merge, starts_with_ci};
use crate::{Collation, Listings, Strategy, INLINE_ROWS_MAX, MAX_WINDOW, STORM_THRESHOLD};

mod live;
mod synthetic;

use synthetic::SyntheticProvider;

struct Harness {
    listings: Listings,
    events: mpsc::Receiver<ListingEvent>,
    sink: EventSink,
}

fn harness(strategy: Strategy) -> Harness {
    let vfs = Arc::new(Vfs::default());
    vfs.register(Arc::new(SyntheticProvider));
    harness_with(vfs, strategy)
}

fn harness_with(vfs: Arc<Vfs>, strategy: Strategy) -> Harness {
    let (tx, events) = mpsc::channel();
    let tx = parking_lot::Mutex::new(tx);
    let sink: EventSink = Arc::new(move |v: Value| {
        let _ = tx.lock().send(serde_json::from_value(v).unwrap());
    });
    Harness {
        listings: Listings::new(
            vfs,
            Collation::new("en", strategy),
            tokio::runtime::Handle::current(),
        ),
        events,
        sink,
    }
}

impl Harness {
    fn open(&self, uri: &str, spec: ListingSpec) -> u32 {
        self.listings
            .open(
                OpenParams {
                    uri: uri.into(),
                    spec,
                },
                self.sink.clone(),
            )
            .unwrap()
            .listing_id
    }

    /// All events up to and including `Complete`.
    fn until_complete(&self) -> Vec<ListingEvent> {
        let mut out = Vec::new();
        loop {
            let ev = self
                .events
                .recv_timeout(Duration::from_secs(20))
                .expect("listing should complete");
            let done = matches!(ev, ListingEvent::Complete { .. });
            out.push(ev);
            if done {
                return out;
            }
        }
    }

    fn next_reset(&self) -> ListingEvent {
        loop {
            let ev = self.events.recv_timeout(Duration::from_secs(20)).unwrap();
            if matches!(ev, ListingEvent::Reset { .. }) {
                return ev;
            }
        }
    }

    fn all_rows(&self, id: u32) -> Vec<Row> {
        let first = decode(&self.listings.rows(id, 0, 0).unwrap()).unwrap();
        let mut rows = Vec::new();
        let mut start = 0;
        while start < first.total {
            let w = decode(&self.listings.rows(id, start, start + MAX_WINDOW).unwrap()).unwrap();
            start += w.rows.len() as u32;
            rows.extend(w.rows);
        }
        rows
    }
}

fn spec(sort: SortKey, direction: SortDirection) -> ListingSpec {
    ListingSpec {
        sort,
        direction,
        ..Default::default()
    }
}

/// Reference ordering computed independently of the listing's merge path.
fn reference_sort(rows: &mut [Row], s: &ListingSpec, collation: &Collation) {
    rows.sort_by(|a, b| {
        if s.directories_first {
            let (da, db) = (
                a.kind == EntryKind::Directory,
                b.kind == EntryKind::Directory,
            );
            if da != db {
                return db.cmp(&da);
            }
        }
        let primary = match s.sort {
            SortKey::Size => a.size.total_cmp(&b.size),
            SortKey::Modified => a.modified.total_cmp(&b.modified),
            _ => Ordering::Equal,
        };
        let ord = primary
            .then_with(|| collation.compare(&a.name, &b.name))
            .then(a.id.cmp(&b.id));
        if s.direction == SortDirection::Desc {
            ord.reverse()
        } else {
            ord
        }
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn incremental_merge_matches_full_sort() {
    for strategy in [Strategy::Keys, Strategy::Compare] {
        let h = harness(strategy);
        // A delay makes batches arrive across several Reset intervals, so merging is exercised.
        let id = h.open("synthetic:?count=30000&delayMs=15", ListingSpec::default());
        let events = h.until_complete();
        let resets = events
            .iter()
            .filter(|e| matches!(e, ListingEvent::Reset { .. }))
            .count();
        assert!(resets >= 2, "expected several merges, got {resets}");

        let merged = h.all_rows(id);
        assert!(
            merged.iter().all(|r| !r.hidden),
            "hidden entries are filtered by default"
        );
        let mut expected = merged.clone();
        reference_sort(
            &mut expected,
            &ListingSpec::default(),
            h.listings.collation(),
        );
        assert_eq!(
            merged.iter().map(|r| r.id).collect::<Vec<_>>(),
            expected.iter().map(|r| r.id).collect::<Vec<_>>(),
            "{strategy:?}"
        );

        // A full re-sort under the same spec must agree with the incremental result.
        h.listings
            .set_spec(SetSpecParams {
                listing_id: id,
                spec: ListingSpec::default(),
            })
            .await
            .unwrap();
        h.next_reset();
        assert_eq!(h.all_rows(id), merged);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn set_spec_sorts_by_size_desc_and_shows_hidden() {
    let h = harness(Strategy::Keys);
    let id = h.open("synthetic:?count=20000", ListingSpec::default());
    h.until_complete();
    let hidden_off = h.all_rows(id).len();

    let s = ListingSpec {
        show_hidden: true,
        ..spec(SortKey::Size, SortDirection::Desc)
    };
    h.listings
        .set_spec(SetSpecParams {
            listing_id: id,
            spec: s.clone(),
        })
        .await
        .unwrap();
    let ListingEvent::Reset {
        total, generation, ..
    } = h.next_reset()
    else {
        unreachable!()
    };
    assert_eq!(total, 20_000);
    assert!(total as usize > hidden_off);

    let rows = h.all_rows(id);
    let mut expected = rows.clone();
    reference_sort(&mut expected, &s, h.listings.collation());
    assert_eq!(rows, expected);
    // Directories first, even when descending.
    let first_file = rows
        .iter()
        .position(|r| r.kind != EntryKind::Directory)
        .unwrap();
    assert!(rows[first_file..]
        .iter()
        .all(|r| r.kind != EntryKind::Directory));
    assert!(rows[first_file].size >= rows[first_file + 1].size);
    assert_eq!(
        decode(&h.listings.rows(id, 0, 1).unwrap())
            .unwrap()
            .generation,
        generation
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn small_folder_rows_are_inline() {
    let h = harness(Strategy::Keys);
    let id = h.open(
        "synthetic:?count=200",
        ListingSpec {
            show_hidden: true,
            ..Default::default()
        },
    );
    let events = h.until_complete();
    let ListingEvent::Reset {
        rows: Some(rows),
        total,
        ..
    } = &events[0]
    else {
        panic!("{:?}", events[0])
    };
    assert_eq!((*total, rows.len()), (200, 200));
    assert_eq!(rows, &h.all_rows(id));
}

#[tokio::test(flavor = "multi_thread")]
async fn large_views_are_not_inline() {
    let h = harness(Strategy::Keys);
    h.open("synthetic:?count=50000", ListingSpec::default());
    let events = h.until_complete();
    let Some(ListingEvent::Reset { rows, total, .. }) = events
        .iter()
        .rev()
        .find(|e| matches!(e, ListingEvent::Reset { .. }))
    else {
        unreachable!()
    };
    assert!(*total > INLINE_ROWS_MAX && rows.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_listing_publishes_and_completes() {
    let h = harness(Strategy::Keys);
    h.open("synthetic:?count=0", ListingSpec::default());
    let events = h.until_complete();
    assert!(matches!(
        events[0],
        ListingEvent::Reset {
            total: 0,
            generation: 1,
            ..
        }
    ));
    assert!(matches!(events[1], ListingEvent::Complete { total: 0, .. }));
}

#[tokio::test(flavor = "multi_thread")]
async fn find_and_filter() {
    let h = harness(Strategy::Keys);
    let id = h.open("synthetic:?count=20000", ListingSpec::default());
    h.until_complete();
    let rows = h.all_rows(id);

    let target = rows
        .iter()
        .position(|r| r.name.starts_with("Report v"))
        .unwrap();
    let found = h
        .listings
        .find(FindParams {
            listing_id: id,
            prefix: "report V".into(),
            from: 0,
        })
        .await
        .unwrap();
    assert_eq!(
        found.index,
        Some(target as u32),
        "type-ahead is case-insensitive"
    );
    // Wraps around from the end.
    let found = h
        .listings
        .find(FindParams {
            listing_id: id,
            prefix: "report v".into(),
            from: rows.len() as u32 - 1,
        })
        .await
        .unwrap();
    assert_eq!(found.index, Some(target as u32));
    let none = h
        .listings
        .find(FindParams {
            listing_id: id,
            prefix: "no such prefix".into(),
            from: 0,
        })
        .await
        .unwrap();
    assert_eq!(none.index, None);

    let s = ListingSpec {
        filter: "ÉTAT".into(),
        ..Default::default()
    };
    h.listings
        .set_spec(SetSpecParams {
            listing_id: id,
            spec: s,
        })
        .await
        .unwrap();
    h.next_reset();
    let filtered = h.all_rows(id);
    assert!(!filtered.is_empty());
    assert!(filtered
        .iter()
        .all(|r| r.name.to_lowercase().contains("état")));
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_and_bad_windows() {
    let h = harness(Strategy::Keys);
    assert_eq!(
        h.listings
            .open(
                OpenParams {
                    uri: "nope:/".into(),
                    spec: Default::default()
                },
                h.sink.clone()
            )
            .unwrap_err()
            .code,
        "noProvider"
    );
    let id = h.open("synthetic:?count=10", ListingSpec::default());
    h.until_complete();
    assert_eq!(
        h.listings.rows(id, 5, 2).unwrap_err().code,
        "invalid_params"
    );
    assert_eq!(
        h.listings.rows(id, 0, MAX_WINDOW + 1).unwrap_err().code,
        "invalid_params"
    );
    // Windows past the end are clamped.
    let w = decode(&h.listings.rows(id, 5, 500).unwrap()).unwrap();
    assert_eq!(w.start, 5);
    assert_eq!(w.rows.len() as u32, w.total - 5);
    h.listings.close(CloseParams { listing_id: id }).unwrap();
    assert_eq!(h.listings.rows(id, 0, 1).unwrap_err().code, "not_found");
}

#[test]
fn merge_is_stable_and_complete() {
    let a = [1, 4, 6, 9];
    let b = [2, 4, 5, 10, 11];
    assert_eq!(
        merge(&a, &b, |x, y| x.cmp(&y)),
        [1, 2, 4, 4, 5, 6, 9, 10, 11]
    );
    assert_eq!(merge(&[], &b, |x, y| x.cmp(&y)), b);
}

#[test]
fn case_insensitive_helpers() {
    assert!(starts_with_ci("Ärger 12", "är"));
    assert!(!starts_with_ci("a", "ab"));
    assert!(contains_ci("Screenshot 2026", "SHOT"));
    assert!(contains_ci("ÉTAT 1.txt", "état"));
}
