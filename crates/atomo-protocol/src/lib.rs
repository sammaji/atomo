//! Types of the internal kernel <-> shell protocol. They may change every
//! release; `cargo test -p atomo-protocol` regenerates their TypeScript in
//! `packages/shell/src/protocol/generated`. Row windows travel in the binary
//! encoding of [`rows`], not as JSON.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub mod rows;
mod vfs;

pub use vfs::*;

/// Returned once per document by `kernel_hello`: the session secret every later call carries.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Hello {
    pub secret: String,
    pub platform: String,
    /// `file://` URI of the user's home directory.
    pub home_uri: String,
    /// Milliseconds since the app process started.
    pub uptime_ms: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SortKey {
    Name,
    Size,
    Modified,
    Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SortDirection {
    Asc,
    Desc,
}

/// How a listing is ordered and filtered. Applied in Rust; the UI only sees windows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ListingSpec {
    pub sort: SortKey,
    pub direction: SortDirection,
    pub directories_first: bool,
    pub show_hidden: bool,
    /// Case-insensitive substring filter on the name ("type-to-filter"). Empty = none.
    pub filter: String,
}

impl Default for ListingSpec {
    fn default() -> Self {
        Self {
            sort: SortKey::Name,
            direction: SortDirection::Asc,
            directories_first: true,
            show_hidden: false,
            filter: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
#[repr(u8)]
pub enum EntryKind {
    #[default]
    File = 0,
    Directory = 1,
    Symlink = 2,
    Special = 3,
}

impl EntryKind {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Directory,
            2 => Self::Symlink,
            3 => Self::Special,
            _ => Self::File,
        }
    }
}

/// One row as JSON. Only used by the small-folder fast path; windows use [`rows`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Row {
    /// Stable entry id within the listing (survives re-sorts; used for selection).
    pub id: u32,
    pub name: String,
    pub kind: EntryKind,
    /// Bytes. f64 so JS gets a plain number (exact up to 2^53).
    pub size: f64,
    /// Unix epoch milliseconds; 0 if unknown.
    pub modified: f64,
    pub hidden: bool,
}

/// Events streamed on the listing's Channel.
///
/// Only `Reset` (the view changed: batch merged, spec changed, or live
/// changes reconciled, with entry ids stable for unchanged rows), `Complete`
/// and `Error` are emitted so far; `Inserted`/`Removed`/`Updated` are not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
#[ts(export)]
pub enum ListingEvent {
    #[serde(rename_all = "camelCase")]
    Reset {
        /// Monotonic per listing; row windows carry it so stale pages are dropped.
        generation: u32,
        /// Rows in the (filtered) view.
        total: u32,
        /// Entries received from the provider so far (before filtering).
        loaded: u32,
        /// Small-folder fast path: the whole view, inline.
        rows: Option<Vec<Row>>,
        /// Milliseconds since `listing.open`.
        elapsed_ms: f64,
        /// Time spent filtering and sorting for this generation.
        sort_ms: f64,
    },
    #[serde(rename_all = "camelCase")]
    Complete {
        generation: u32,
        total: u32,
        loaded: u32,
        elapsed_ms: f64,
    },
    #[serde(rename_all = "camelCase")]
    Error { message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpenParams {
    pub uri: String,
    pub spec: ListingSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpenResult {
    pub listing_id: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SetSpecParams {
    pub listing_id: u32,
    pub spec: ListingSpec,
}

/// Type-ahead: first row at or after `from` (wrapping) whose name starts with `prefix`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FindParams {
    pub listing_id: u32,
    pub prefix: String,
    pub from: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FindResult {
    pub index: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CloseParams {
    pub listing_id: u32,
}

/// `listing.indexOf`: where `name` sits in the current view ("reveal after
/// rename/create"). `None` if absent or filtered out.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct IndexOfParams {
    pub listing_id: u32,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct IndexOfResult {
    pub index: Option<u32>,
    /// The view generation the index refers to.
    pub generation: u32,
}

/// `listing.entry`: the full entry at `index` of the current view.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EntryAtParams {
    pub listing_id: u32,
    pub index: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EntryAtResult {
    pub generation: u32,
    /// Stable entry id (as in rows).
    pub id: u32,
    pub entry: VfsEntry,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_tagged_camel_case() {
        let ev = ListingEvent::Complete {
            generation: 3,
            total: 10,
            loaded: 12,
            elapsed_ms: 1.5,
        };
        let json = serde_json::to_string(&ev).unwrap();
        assert_eq!(
            json,
            r#"{"type":"complete","generation":3,"total":10,"loaded":12,"elapsedMs":1.5}"#
        );
    }
}
