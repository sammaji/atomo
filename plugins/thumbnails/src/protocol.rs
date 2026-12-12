//! Parameters, results and events of the `thumbnails.*` methods.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ThumbState {
    /// `url` is set; use it as `<img src>`.
    Ready,
    /// Being generated; a `thumbnails.ready` event follows.
    Pending,
    /// No thumbnail: show the file-type icon.
    None,
}

/// One item of a `thumbnails.request` result or `thumbnails.ready` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ThumbResult {
    /// As requested.
    pub uri: String,
    /// As requested (CSS pixels).
    pub size: u32,
    pub scale: u32,
    pub state: ThumbState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub url: Option<String>,
}

/// `thumbnails.request`.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ThumbRequestParams {
    pub uris: Vec<String>,
    /// CSS pixels; rounded up to a bucket (128, 256, 512, 1024).
    pub size: u32,
    /// Device pixel ratio, 1–3 (default 1).
    #[serde(default)]
    #[ts(optional)]
    pub scale: Option<u32>,
    /// Higher runs first (e.g. visible rows 1, prefetch 0). Default 0.
    #[serde(default)]
    #[ts(optional)]
    pub priority: Option<i32>,
}

/// `thumbnails.cancel`: the rows scrolled away.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ThumbCancelParams {
    pub uris: Vec<String>,
}

/// The `thumbnails.ready` payload.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ThumbsReadyEvent {
    pub items: Vec<ThumbResult>,
}
