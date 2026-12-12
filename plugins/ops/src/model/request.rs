//! What callers ask for: operation kinds, request options and policies.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Operation kinds. Hook contributions list these in `ops`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum OpKind {
    Copy,
    Move,
    Rename,
    CreateDir,
    CreateFile,
    Trash,
    DeletePermanently,
    /// Put trashed items back (what undoing a trash does).
    Restore,
    /// Jobs only: running an undo record.
    Undo,
    /// Jobs only: running a redo record.
    Redo,
}

impl OpKind {
    pub fn name(self) -> &'static str {
        match self {
            OpKind::Copy => "copy",
            OpKind::Move => "move",
            OpKind::Rename => "rename",
            OpKind::CreateDir => "create-dir",
            OpKind::CreateFile => "create-file",
            OpKind::Trash => "trash",
            OpKind::DeletePermanently => "delete-permanently",
            OpKind::Restore => "restore",
            OpKind::Undo => "undo",
            OpKind::Redo => "redo",
        }
    }
}

/// What to do when a target already exists (or, for undo, when an item
/// changed since the operation). Never a silent clobber: `ask` is the default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ConflictPolicy {
    /// Report the conflict in the plan; the job waits for a resolution.
    #[default]
    Ask,
    /// Leave the target alone and skip this item (and its subtree).
    Skip,
    /// Move the existing target aside (trash, or the backup store) and put
    /// the new item in its place; undo restores it. For undo conflicts:
    /// proceed although the item changed.
    Replace,
    /// Give the new item a free Finder-style name (`name 2.ext`).
    KeepBoth,
    /// Replace when the source is newer (modification time), else skip;
    /// folders merge with the same rule for their contents.
    ReplaceIfNewer,
    /// Folder onto folder: merge contents (their conflicts are reported in
    /// turn). Anything else: like `ask`.
    MergeFolders,
}

/// What a job does when one item fails (after retries of transient errors).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpErrorPolicy")]
pub enum ErrorPolicy {
    /// Pause in `waitingForDecision` until `jobs.resolve`.
    #[default]
    Ask,
    /// Record the error and continue.
    Skip,
    /// Stop the job (what was applied stays applied, and undoable).
    Abort,
}

/// A decision for a failed item (`jobs.resolve`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpErrorDecision")]
pub enum ErrorDecision {
    Skip,
    Retry,
    Abort,
}

/// The serializable part of a `TrashRecord` (`atomo_vfs::TrashRecord`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpTrashRef")]
pub struct TrashRef {
    pub original: String,
    pub token: String,
    #[ts(type = "number")]
    pub trashed_ms: i64,
}

impl From<atomo_vfs::TrashRecord> for TrashRef {
    fn from(r: atomo_vfs::TrashRecord) -> Self {
        TrashRef {
            original: r.original,
            token: r.token,
            trashed_ms: r.trashed_ms,
        }
    }
}

impl From<&TrashRef> for atomo_vfs::TrashRecord {
    fn from(r: &TrashRef) -> Self {
        atomo_vfs::TrashRecord {
            original: r.original.clone(),
            token: r.token.clone(),
            trashed_ms: r.trashed_ms,
        }
    }
}

/// Request options; which ones apply depends on the kind.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct OpOptions {
    /// Default policy for every conflict of this request.
    #[ts(optional, as = "Option<ConflictPolicy>")]
    pub conflict: ConflictPolicy,
    #[ts(optional, as = "Option<ErrorPolicy>")]
    pub on_error: ErrorPolicy,
    /// `rename`: the new names, parallel to `sources`. `create-dir` /
    /// `create-file`: the name to create (default: a free "untitled" name).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub names: Vec<String>,
    /// `create-file`: an `atomo.ops/templates` ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub template: Option<String>,
    /// `create-file`: initial text content (without a template).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub content: Option<String>,
    /// `delete-permanently`: required (the UI warned). `trash` with
    /// `ops.confirmTrash`: the user already confirmed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub confirmed: bool,
    /// `restore`: the trash records to put back.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<TrashRef>>")]
    pub records: Vec<TrashRef>,
}

/// An operation request: `{kind, sources, target?, options}`.
///
/// - `copy` / `move`: `target` is the destination directory.
/// - `rename`: `options.names[i]` is the new name of `sources[i]` (or, for
///   one item, `target` is the new name).
/// - `create-dir` / `create-file`: `target` is the parent directory.
/// - `trash` / `delete-permanently`: `sources` only.
/// - `restore`: `options.records`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpRequest {
    pub kind: OpKind,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target: Option<String>,
    #[serde(default)]
    pub options: OpOptions,
}

impl OpRequest {
    pub fn new(kind: OpKind, sources: Vec<String>, target: Option<String>) -> Self {
        OpRequest {
            kind,
            sources,
            target,
            options: OpOptions::default(),
        }
    }

    pub fn conflict(mut self, policy: ConflictPolicy) -> Self {
        self.options.conflict = policy;
        self
    }

    pub fn on_error(mut self, policy: ErrorPolicy) -> Self {
        self.options.on_error = policy;
        self
    }
}
