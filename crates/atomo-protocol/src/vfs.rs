//! Types of the `vfs.*` methods and the `vfs.changed` event.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::EntryKind;

/// An entry as JSON (`vfs.stat`, `listing.entry`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct VfsEntry {
    /// Canonical URI.
    pub uri: String,
    pub name: String,
    pub kind: EntryKind,
    /// Bytes. f64 so JS gets a plain number (exact up to 2^53).
    pub size: f64,
    /// Unix epoch milliseconds; 0 if unknown.
    pub modified: f64,
    pub created: f64,
    /// Change identity as 16 hex digits ("0000000000000000" = unknown).
    pub version: String,
    pub hidden: bool,
    pub readonly: bool,
    pub executable: bool,
    /// Cloud placeholder: content not local.
    pub placeholder: bool,
    /// Symlink resolving to a directory.
    pub link_to_dir: bool,
    /// Symlinks only (`vfs.stat`), as stored.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symlink_target: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UriParams {
    pub uri: String,
}

/// `vfs.parent`, `vfs.canonicalize`: a URI or `null` (no parent).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UriResult {
    pub uri: Option<String>,
}

/// One breadcrumb (`vfs.segments`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UriSegment {
    pub label: String,
    pub uri: String,
}

/// A registered or contributed provider (`vfs.providers`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ProviderInfo {
    pub scheme: String,
    pub label: String,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Manifest spellings (`"server-side-copy"`…); the provider's runtime truth
    /// when registered, else what its manifest declares.
    pub capabilities: Vec<String>,
    /// `native | poll | none`.
    pub watch: String,
    #[serde(rename = "virtual")]
    pub is_virtual: bool,
    /// A provider is registered for the scheme (its plugin is active).
    pub available: bool,
    /// The plugin that contributed it, if any.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum VfsChangeKind {
    Created,
    Removed,
    Modified,
    /// Anything in the directory may have changed.
    Rescan,
}

/// Payload of the `vfs.changed` kernel event: coalesced changes, one record
/// per affected directory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct VfsChangedEvent {
    pub changes: Vec<DirChange>,
    /// Changes were dropped (a storm overflowed the buffer): refresh every
    /// directory you display.
    pub overflow: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DirChange {
    /// Canonical URI of the directory whose children changed.
    pub uri: String,
    pub kinds: Vec<VfsChangeKind>,
    /// Changed child names, at most [`DirChange::MAX_NAMES`]; when there were
    /// more (or a rescan), `rescan` is true and names are incomplete.
    pub names: Vec<String>,
    pub rescan: bool,
}

impl DirChange {
    pub const MAX_NAMES: usize = 64;
}

/// `vfs.read`: a chunk as base64 (default), or the whole file as text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct VfsReadParams {
    pub uri: String,
    /// Byte offset (base64 only).
    #[serde(default)]
    #[ts(optional, as = "Option<f64>")]
    pub offset: u64,
    /// Bytes to read (base64 only; default 64 KiB, at most 1 MiB per call).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, as = "Option<f64>")]
    pub length: Option<usize>,
    #[serde(default)]
    #[ts(optional, as = "Option<ReadEncoding>")]
    pub encoding: ReadEncoding,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ReadEncoding {
    /// A chunk as standard base64 in `data`.
    #[default]
    Base64,
    /// The whole file as UTF-8 in `text` (fails `tooLarge` past the text cap,
    /// `invalidEncoding` if it is not UTF-8).
    Utf8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct VfsReadResult {
    /// Standard base64 (`encoding: "base64"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub data: Option<String>,
    /// The content (`encoding: "utf8"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub text: Option<String>,
    /// Bytes returned.
    pub size: f64,
    /// Nothing follows what was returned.
    pub eof: bool,
    /// The file's version when it was read: pass it to `vfs.write` as
    /// `expectVersion` to save only if nobody changed it meanwhile.
    pub version: String,
}

/// `vfs.write`: create or atomically replace a file. Exactly one of `text`
/// and `base64`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct VfsWriteParams {
    pub uri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub base64: Option<String>,
    /// Fail `conflict` unless the file still has this version (from
    /// `vfs.read`, `vfs.stat` or a previous write). Without it, an existing
    /// file is replaced unconditionally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expect_version: Option<String>,
}

/// `vfs.diskUsage`: what takes up the space under `uri`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiskUsageParams {
    pub uri: String,
    /// Levels below `uri` reported as nodes (default 6); deeper levels only
    /// add to their ancestors' totals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub max_depth: Option<u32>,
    /// Children smaller than this fraction of their parent are grouped into
    /// one `(other)` node (default 0.002).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub min_fraction: Option<f64>,
}

/// One node of a disk-usage tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UsageNode {
    /// The entry's name, or `(other)` for grouped small children.
    pub name: String,
    /// Canonical URI (for `(other)`: the parent's).
    pub uri: String,
    /// `special` for an `(other)` group.
    pub kind: EntryKind,
    /// Bytes, recursive: on local disks the space allocated on disk,
    /// elsewhere the files' sizes. Hard links count once.
    pub size: f64,
    /// Files (everything but directories), recursive.
    pub count: f64,
    /// Largest first; empty past `maxDepth`.
    pub children: Vec<UsageNode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiskUsageResult {
    pub root: UsageNode,
    /// Entries looked at.
    pub scanned: f64,
    pub bytes: f64,
    /// Entries that could not be read (permissions, vanished mid-scan).
    pub errors: f64,
    pub elapsed_ms: f64,
}

/// Messages on the `vfs.diskUsage` channel before the result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
#[ts(export)]
pub enum DiskUsageEvent {
    /// First message: `events.unsubscribe { subscriptionId }` cancels the scan.
    #[serde(rename_all = "camelCase")]
    Started { subscription_id: u32 },
    /// About every 100 ms while scanning.
    Progress { scanned: f64, bytes: f64 },
}
