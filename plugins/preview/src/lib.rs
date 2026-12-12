//! `atomo.preview`: previewer resolution and scoped capability URLs for file
//! content. This is the backend half; previewers themselves are frontend
//! contributions.
//!
//! - **Previewers** (`atomo.preview/previewers`, `ranked`): ranked per resource
//!   by their selector ([`atomo_types::rank`]) with the user's
//!   `preview.associations` (glob → previewer ID) winning. Resolution is data
//!   only, so the shell picks a previewer without running plugin code
//!   (`preview.resolve`).
//! - **Capability URLs**: `preview.open {uri}` mints an unguessable token
//!   (128 random bits) bound to exactly one canonical URI and returns
//!   `atomo-fs://localhost/<token>/<name>` (`http://atomo-fs.localhost/…` on
//!   Windows, see [`http`]). The token dies on `preview.close`, after
//!   `preview.tokenIdleSeconds` without a request, or as soon as the file is
//!   not readable anymore.
//! - **Serving** ([`Preview::serve`]): `Range` is implemented here (Tauri
//!   buffers protocol responses, so every ranged response is capped at
//!   [`http::MAX_CHUNK`]). Every response carries `X-Content-Type-Options:
//!   nosniff` and the sandboxing [`CONTENT_CSP`], so even an HTML or SVG file
//!   opened directly gets no scripts, no network and an opaque origin: file
//!   content is untrusted and must never run with the app's privileges.

mod grants;
pub mod http;
mod plugin;
mod previewer;
mod protocol;
mod serve;
mod service;

use std::time::Duration;

pub use http::{host_url, host_url_for, Served};
pub use plugin::PreviewPlugin;
pub use previewer::{previewers_from, PreviewRender, PreviewSurface, Previewer};
pub use protocol::{PreviewCloseParams, PreviewOpenResult, PreviewUriParams, PreviewerMatch};
pub use service::Preview;

pub const PREVIEWERS_POINT: &str = "atomo.preview/previewers";
/// The capability-URL scheme.
pub const SCHEME: &str = "atomo-fs";
pub const ASSOCIATIONS_SETTING: &str = "preview.associations";
pub const IDLE_SETTING: &str = "preview.tokenIdleSeconds";
pub const DEFAULT_IDLE: Duration = Duration::from_secs(600);

/// Sent with every `atomo-fs` response: whatever the content is, it renders
/// without scripts, network or a real origin.
pub const CONTENT_CSP: &str =
    "default-src 'none'; img-src 'self'; media-src 'self'; style-src 'unsafe-inline'; sandbox";

#[cfg(test)]
mod tests;
