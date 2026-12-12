//! A test provider: `synthetic:?count=N&seed=S&delayMs=D` lists `count`
//! deterministic entries whose names exercise natural sort and collation
//! (numbers inside names, mixed case, accents, CJK, dot-files, ~10% folders).
//! `delayMs` sleeps between batches to imitate a slow disk or a network provider.

use std::time::Duration;

use atomo_vfs::{
    version_of, Batch, BatchSender, BoxFuture, Capabilities, Entry, EntryKind, Provider, Url,
    VfsResult, BATCH_SIZE, FIRST_BATCH_SIZE,
};
use tokio_util::sync::CancellationToken;

pub(super) struct SyntheticProvider;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Params {
    count: u32,
    seed: u64,
    delay_ms: u64,
}

impl Params {
    fn from_url(uri: &Url) -> Self {
        let mut p = Params {
            count: 10_000,
            seed: 1,
            delay_ms: 0,
        };
        for (k, v) in uri.query_pairs() {
            match &*k {
                "count" => p.count = v.parse().unwrap_or(p.count),
                "seed" => p.seed = v.parse().unwrap_or(p.seed),
                "delayMs" => p.delay_ms = v.parse().unwrap_or(p.delay_ms),
                _ => {}
            }
        }
        p
    }
}

impl Provider for SyntheticProvider {
    fn scheme(&self) -> &'static str {
        "synthetic"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::NONE
    }

    /// Every `synthetic:` URI is one (virtual) folder.
    fn stat<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Entry>> {
        let p = Params::from_url(uri);
        Box::pin(async move {
            Ok(Entry {
                version: version_of(&[p.seed, p.count as u64]),
                ..Entry::dir("")
            })
        })
    }

    fn list(&self, uri: &Url, tx: BatchSender, cancel: CancellationToken) {
        let params = Params::from_url(uri);
        tokio::task::spawn_blocking(move || {
            let mut next = 0u32;
            let mut batch_size = FIRST_BATCH_SIZE as u32;
            loop {
                let end = next.saturating_add(batch_size).min(params.count);
                let entries = (next..end).map(|i| entry(params.seed, i)).collect();
                let done = end == params.count;
                if cancel.is_cancelled()
                    || tx.blocking_send(Ok(Batch { entries, done })).is_err()
                    || done
                {
                    return;
                }
                next = end;
                batch_size = BATCH_SIZE as u32;
                if params.delay_ms > 0 {
                    std::thread::sleep(Duration::from_millis(params.delay_ms));
                }
            }
        });
    }
}

/// splitmix64: tiny, fast, deterministic.
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

const DIRS: &[&str] = &[
    "Folder",
    "Archive",
    "Projects",
    "backup",
    "Ärger",
    "クライアント",
    "node_modules",
    "Q",
];
const FILES: &[(&str, &str)] = &[
    ("IMG_", ".JPG"),
    ("photo ", ".png"),
    ("Report v", ".pdf"),
    ("report v", ".PDF"),
    ("état ", ".txt"),
    ("日本語ノート ", ".md"),
    ("track", ".flac"),
    ("Screenshot 2026-03-", ".png"),
    ("zz-", ".log"),
    ("a", ".rs"),
];

fn entry(seed: u64, i: u32) -> Entry {
    let r = mix(seed ^ (i as u64).wrapping_mul(0x2545_f491_4f6c_dd1d));
    let hidden = r.is_multiple_of(37);
    let is_dir = (r >> 8).is_multiple_of(10);
    let dot = if hidden { "." } else { "" };
    let (name, kind, size) = if is_dir {
        let base = DIRS[((r >> 16) as usize) % DIRS.len()];
        (format!("{dot}{base} {i}"), EntryKind::Directory, 0)
    } else {
        let (prefix, ext) = FILES[((r >> 16) as usize) % FILES.len()];
        // Log-uniform sizes from bytes to GiB.
        let size = 1u64 << ((r >> 24) % 31);
        (
            format!("{dot}{prefix}{i}{ext}"),
            EntryKind::File,
            size + (r >> 40) % size.max(1),
        )
    };
    // Spread over 2015..2026.
    let modified_ms = 1_420_070_400_000 + ((r >> 4) % 378_691_200_000) as i64;
    Entry {
        name: name.into_boxed_str(),
        kind,
        size,
        modified_ms,
        created_ms: modified_ms,
        version: version_of(&[seed, i as u64]),
        hidden,
        ..Default::default()
    }
}

#[test]
fn params_parse() {
    let p = Params::from_url(&Url::parse("synthetic:?count=42&seed=7&delayMs=3").unwrap());
    assert_eq!(
        p,
        Params {
            count: 42,
            seed: 7,
            delay_ms: 3
        }
    );
}

#[test]
fn entries_are_deterministic_and_unique() {
    assert_eq!(entry(1, 5), entry(1, 5));
    let names: std::collections::HashSet<_> = (0..10_000).map(|i| entry(1, i).name).collect();
    assert_eq!(names.len(), 10_000);
}
