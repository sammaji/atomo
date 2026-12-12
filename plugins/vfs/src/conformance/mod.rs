//! The `vfs` conformance kit: an executable specification of
//! the provider contract, run through the router exactly as plugins use it.
//!
//! ```ignore
//! #[tokio::test(flavor = "multi_thread")]
//! async fn conformance() {
//!     atomo_vfs::conformance::run(|| my_fixture(), Options::default()).await;
//! }
//! ```
//!
//! Each case gets a fresh [`Fixture`] (a router with the provider registered
//! and an empty writable directory). Cases whose capabilities the provider
//! (or the fixture's volume) lacks are skipped and reported. [`run`] panics
//! listing every failure, so one test covers the whole contract.
//!
//! Covered: write/read/stat round trips, partial and out-of-range reads,
//! create-new and overwrite rules, versions, writer abort and drop, directory
//! rules and error categories, delete rules, rename/overwrite rules, case-only
//! renames, concurrent renames to one target, Unicode names (NFC/NFD, CJK,
//! emoji, URI-special characters), case sensitivity matching the declared
//! capability, hostile names, canonical URI equivalents, paged listing of a
//! large directory, listing cancellation, server-side copy, trash/restore,
//! router change events, native watch events and watch reference counting.

use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use url::Url;

use crate::{uri, Capabilities, Vfs, VfsError, WriteOptions, BATCH_SIZE};

/// Creates or modifies a file by name, bypassing the router.
pub type Touch = Box<dyn Fn(&str) + Send + Sync>;

/// What one case runs against.
pub struct Fixture {
    pub vfs: Arc<Vfs>,
    /// An empty, writable directory owned by this fixture.
    pub root: Url,
    /// Create or modify the file `name` directly in `root`, bypassing the
    /// router, so native watching can be observed. `None` skips that case.
    pub touch: Option<Touch>,
    /// Dropped after the case (e.g. a `tempfile::TempDir`).
    pub guard: Option<Box<dyn Any + Send + Sync>>,
}

#[derive(Debug, Clone)]
pub struct Options {
    /// Exercise trash and restore. Off by default for providers whose trash
    /// is the user's real one, when the environment cannot be trusted (CI).
    pub trash: bool,
    /// Entries in the large-directory case (more than one page).
    pub large_dir: usize,
    /// Case names to skip, with a reason in the provider's test.
    pub skip: Vec<&'static str>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            trash: true,
            large_dir: 2 * BATCH_SIZE + 100,
            skip: vec![],
        }
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub passed: Vec<&'static str>,
    pub skipped: Vec<(&'static str, String)>,
}

type CaseResult = Result<(), String>;
type CaseFn =
    for<'a> fn(&'a Fixture, &'a Options) -> Pin<Box<dyn Future<Output = CaseResult> + Send + 'a>>;

macro_rules! ensure {
    ($cond:expr, $($fmt:tt)+) => {
        if !$cond {
            return Err(format!($($fmt)+));
        }
    };
}

macro_rules! cases {
    ($($name:literal => $caps:expr, $f:ident;)*) => {
        const CASES: &[(&str, Capabilities, CaseFn)] = &[$(($name, $caps, |fx, o| Box::pin($f(fx, o)))),*];
    };
}

mod changes;
mod files;
mod listing;
mod names;
mod tree;

use changes::{native_watch, router_change_events, watch_refcount};
use files::{
    create_new_never_clobbers, overwrite_changes_version, partial_reads, write_read_stat,
    writer_abort_and_drop,
};
use listing::{large_directory_paging, list_cancellation};
use names::{canonical_equivalents, case_sensitivity, hostile_names, unicode_names};
use tree::{
    concurrent_renames, delete_rules, directory_rules, rename_case_only, rename_rules,
    server_side_copy, trash_restore,
};

const W: Capabilities = Capabilities::WRITE;
const R: Capabilities = Capabilities::WRITE.union(Capabilities::RENAME);

cases! {
    "write-read-stat" => W, write_read_stat;
    "partial-reads" => W, partial_reads;
    "create-new-never-clobbers" => W, create_new_never_clobbers;
    "overwrite-changes-version" => W, overwrite_changes_version;
    "writer-abort-and-drop" => W, writer_abort_and_drop;
    "directory-rules" => W, directory_rules;
    "delete-rules" => W, delete_rules;
    "rename-rules" => R, rename_rules;
    "rename-case-only" => R, rename_case_only;
    "concurrent-renames" => R, concurrent_renames;
    "unicode-names" => W, unicode_names;
    "case-sensitivity" => W, case_sensitivity;
    "hostile-names" => W, hostile_names;
    "canonical-equivalents" => W, canonical_equivalents;
    "large-directory-paging" => W, large_directory_paging;
    "list-cancellation" => W, list_cancellation;
    "server-side-copy" => W.union(Capabilities::SERVER_SIDE_COPY), server_side_copy;
    "trash-restore" => W.union(Capabilities::TRASH), trash_restore;
    "router-change-events" => W, router_change_events;
    "native-watch" => W.union(Capabilities::WATCH), native_watch;
    "watch-refcount" => Capabilities::NONE, watch_refcount;
}

/// Run every applicable case; panics with all failures.
pub async fn run(make: impl Fn() -> Fixture, options: Options) -> Report {
    let mut report = Report::default();
    let mut failures = Vec::new();
    for (name, caps, case) in CASES {
        if let Some(why) = options.skip.iter().find(|s| *s == name) {
            report
                .skipped
                .push((name, format!("skipped by the provider's test ({why})")));
            continue;
        }
        let fx = make();
        let have = fx.vfs.capabilities(&fx.root).unwrap_or(Capabilities::NONE);
        if !have.contains(*caps) {
            report
                .skipped
                .push((name, format!("needs {:?}", caps.without(have))));
            continue;
        }
        if *name == "trash-restore" && !options.trash {
            report.skipped.push((name, "Options::trash is off".into()));
            continue;
        }
        if *name == "native-watch" && fx.touch.is_none() {
            report
                .skipped
                .push((name, "the fixture has no `touch`".into()));
            continue;
        }
        match tokio::time::timeout(Duration::from_secs(60), case(&fx, &options)).await {
            Ok(Ok(())) => report.passed.push(name),
            Ok(Err(e)) => failures.push(format!("{name}: {e}")),
            Err(_) => failures.push(format!("{name}: timed out")),
        }
    }
    assert!(
        failures.is_empty(),
        "vfs conformance: {} failed, {} passed\n  {}",
        failures.len(),
        report.passed.len(),
        failures.join("\n  ")
    );
    report
}

fn child(fx: &Fixture, name: &str) -> Url {
    uri::join(&fx.root, name).expect("valid test name")
}

async fn put(fx: &Fixture, name: &str, data: &[u8]) -> Result<Url, String> {
    let u = child(fx, name);
    fx.vfs
        .write(&u, data.to_vec(), WriteOptions::overwrite())
        .await
        .map_err(|e| format!("write {name}: {e}"))?;
    Ok(u)
}

async fn content(fx: &Fixture, u: &Url) -> Result<Vec<u8>, String> {
    fx.vfs
        .read_to_end(u, 1 << 24)
        .await
        .map_err(|e| format!("read {u}: {e}"))
}

async fn sorted_names(fx: &Fixture, dir: &Url) -> Result<Vec<String>, String> {
    let mut v: Vec<String> = fx
        .vfs
        .list_all(dir)
        .await
        .map_err(|e| format!("list {dir}: {e}"))?
        .into_iter()
        .map(|e| e.name.into())
        .collect();
    v.sort();
    Ok(v)
}

fn code<T>(r: &Result<T, VfsError>) -> &'static str {
    match r {
        Ok(_) => "ok",
        Err(e) => e.code(),
    }
}
