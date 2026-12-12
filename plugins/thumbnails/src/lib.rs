//! `atomo.thumbnails`: the thumbnail pipeline.
//!
//! 1. **Key** ([`cache::thumb_key`]): canonical URI key, `entry.version`, size
//!    bucket × scale, `generatorId@version`.
//! 2. **Cache** ([`cache::Cache`]): memory LRU, content-addressed disk cache
//!    capped by `thumbnails.diskCacheMaxBytes`, and a negative cache.
//! 3. **Select**: `atomo.thumbnails/generators` contributions ranked by their
//!    selector ([`atomo_types::rank`]); a contribution runs once a
//!    [`Generator`] with its ID is registered, natively here or by the WASM
//!    runtime (`atomo.thumbnails-image` is the default image generator).
//!    Built in, both priority `fallback`: [`ImageGenerator`] (used when the
//!    WASM plugin is disabled) and the OS fallback [`OsGenerator`].
//! 4. **Generate**: a global concurrency cap (≈ cores), per-scheme caps for
//!    anything not local, a queue ordered by request priority then recency
//!    (newer visible rows jump older ones), cancellation when rows scroll
//!    away (`thumbnails.cancel`), and a deadline.
//! 5. **Deliver**: `atomo-thumb://localhost/<key>` (Windows:
//!    `http://atomo-thumb.localhost/<key>`), served by the app's protocol
//!    handler through [`Thumbnails::handle`] with immutable caching.
//!
//! Protocol: `thumbnails.request {uris, size, scale?, priority?}` →
//! [`ThumbResult`]`[]` (cache hits are `ready` at once, misses `pending`),
//! `thumbnails.cancel {uris}`. Event: `thumbnails.ready {items: ThumbResult[]}`,
//! coalesced, one item per pending request when it resolves (`ready` with a
//! URL, or `none`: show the file-type icon).

pub mod cache;
mod generator;
mod image_gen;
mod os_gen;
mod plugin;
mod protocol;
mod sched;
mod service;

use std::future::Future;
use std::pin::Pin;

use atomo_preview::host_url;

pub use cache::{bucket, edge, Thumb, BUCKETS};
pub use generator::{builtin_specs, specs_from, GenInput, Generator, GeneratorSpec, ThumbError};
pub use image_gen::{render as render_image, ImageGenerator, IMAGE_GENERATOR};
pub use os_gen::{freedesktop, OsGenerator, OS_GENERATOR};
pub use plugin::ThumbnailsPlugin;
pub use protocol::{
    ThumbCancelParams, ThumbRequestParams, ThumbResult, ThumbState, ThumbsReadyEvent,
};
pub use service::{Config, Thumbnails};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub const GENERATORS_POINT: &str = "atomo.thumbnails/generators";
pub const SCHEME: &str = "atomo-thumb";
pub const DISK_MAX_SETTING: &str = "thumbnails.diskCacheMaxBytes";
pub const READY_EVENT: &str = "thumbnails.ready";

/// The URL a thumbnail is served at.
pub fn thumb_url(key: &str) -> String {
    host_url(SCHEME, key)
}

#[cfg(test)]
mod tests;
