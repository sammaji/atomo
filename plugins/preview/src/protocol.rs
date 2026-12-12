//! Parameters and results of the `preview.*` protocol methods.

use atomo_protocol::VfsEntry;
use atomo_types::{Priority, Specificity};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{PreviewRender, PreviewSurface};

/// `preview.open {uri}` / `preview.resolve {uri}`.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PreviewUriParams {
    pub uri: String,
}

/// `preview.close {token}`.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PreviewCloseParams {
    pub token: String,
}

/// `preview.open` result: a capability URL for one resource.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PreviewOpenResult {
    pub token: String,
    /// `atomo-fs://localhost/<token>/<name>` (`http://atomo-fs.localhost/…` on Windows).
    pub url: String,
    pub entry: VfsEntry,
    /// Detected from the name, confirmed by content when ambiguous.
    pub mime: String,
}

/// One applicable previewer (`preview.resolve` result item), winner first.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PreviewerMatch {
    pub id: String,
    pub title: String,
    /// The contributing plugin (activate it before rendering).
    pub plugin: String,
    pub render: PreviewRender,
    pub surfaces: Vec<PreviewSurface>,
    pub priority: Priority,
    pub streaming: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub max_size: Option<u64>,
    /// The resource exceeds `maxSize` and the previewer can't stream: show the
    /// "too large" fallback.
    pub too_large: bool,
    pub is_default: bool,
    pub associated: bool,
    pub specificity: Option<Specificity>,
}
