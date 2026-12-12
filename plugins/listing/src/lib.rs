//! `atomo.listing`: the live, sorted, filtered model of a directory.
//!
//! A listing is a Rust-side materialized view over a provider's entries. The UI
//! never holds the listing; it asks for windows (`rows`) and is told when the
//! view changes (`Reset`). Readers are lock-free (`ArcSwap` of an immutable
//! snapshot); writers (batch integration, `setSpec`) serialize on a mutex and
//! do their work on blocking threads, never under a reader-visible lock.
//!
//! Loading: the first batch is integrated and published immediately (first
//! paint), later batches are coalesced and merged at most every
//! [`RESET_INTERVAL`]: sort the new batch, then a linear merge into the view.
//!
//! Live: each open listing watches its directory ([`Vfs::watch`], reference
//! counted, released on `close`) and follows [`Vfs::changes`]. Changes are
//! debounced, the changed names re-stat'ed and reconciled into the view with
//! stable entry ids for unchanged and updated rows; a storm (more than
//! [`STORM_THRESHOLD`] names in one window, or a lagged change stream) becomes
//! one full re-list, reconciled the same way. Every reconcile is published as
//! a `Reset` with a new generation; `Inserted`/`Removed`/`Updated` are not
//! emitted yet.
//!
//! Not yet: selection resolved in Rust, grouping, plugin properties and
//! enrichment. Removed entries stay in their chunk as tombstones until the
//! listing is reopened.
//!
//! [`Vfs::watch`]: atomo_vfs::Vfs::watch
//! [`Vfs::changes`]: atomo_vfs::Vfs::changes

mod chunk;
mod collation;
mod listing;
mod live;
mod order;
mod plugin;
mod service;

use std::time::Duration;

pub use collation::{Collation, Strategy};
pub use live::{LIVE_DEBOUNCE, STORM_MAX_DELAY, STORM_THRESHOLD};
pub use plugin::ListingPlugin;
pub use service::Listings;

/// Views at most this large are sent inline with `Reset`, so small folders
/// paint without a follow-up `rows` round trip.
pub const INLINE_ROWS_MAX: u32 = 5_000;
/// Minimum time between `Reset`s while a large listing is still loading.
pub const RESET_INTERVAL: Duration = Duration::from_millis(100);
/// Largest window a single `rows` call may request.
pub const MAX_WINDOW: u32 = 10_000;

#[cfg(test)]
mod tests;
