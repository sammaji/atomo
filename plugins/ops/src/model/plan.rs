//! Plans: expanded steps, conflicts and totals, ready to apply.

use std::collections::BTreeMap;

use atomo_protocol::EntryKind;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{version_hex, ConflictPolicy, OpKind, TrashRef};

/// How bytes get from source to target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpStrategy")]
pub enum Strategy {
    /// Within one provider: an atomic rename.
    Rename,
    /// Within one provider: clone / reflink / server-side copy.
    ServerCopy,
    /// Chunked read → atomic writer, bounded memory; a move then verifies the
    /// size and deletes the source.
    Stream,
}

/// One primitive effect. Steps of a plan, inverses in the journal and undo
/// records are all lists of these.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "op", rename_all = "camelCase")]
#[ts(export, rename = "OpAction")]
pub enum Action {
    /// `scaffold`: created to hold streamed children; undone by removing it
    /// if empty (rather than trashing it).
    CreateDir {
        uri: String,
        scaffold: bool,
    },
    CreateFile {
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        content: Option<String>,
    },
    Copy {
        from: String,
        to: String,
        strategy: Strategy,
        recursive: bool,
    },
    Move {
        from: String,
        to: String,
        strategy: Strategy,
    },
    Trash {
        uri: String,
    },
    Delete {
        uri: String,
        recursive: bool,
    },
    Restore {
        record: TrashRef,
    },
    /// Remove a directory a streamed move emptied (kept if anything remains).
    RemoveDirIfEmpty {
        uri: String,
    },
    /// Write a backup-store snapshot back to `uri` (undo of a replace).
    RestoreBackup {
        uri: String,
        backup: String,
    },
}

impl Action {
    /// The URI the action creates or changes (its target).
    pub fn target(&self) -> &str {
        match self {
            Action::CreateDir { uri, .. }
            | Action::CreateFile { uri, .. }
            | Action::Trash { uri }
            | Action::Delete { uri, .. }
            | Action::RemoveDirIfEmpty { uri }
            | Action::RestoreBackup { uri, .. } => uri,
            Action::Copy { to, .. } | Action::Move { to, .. } => to,
            Action::Restore { record } => &record.original,
        }
    }

    /// The existing item the action consumes, if any.
    pub fn source(&self) -> Option<&str> {
        match self {
            Action::Copy { from, .. } | Action::Move { from, .. } => Some(from),
            Action::Trash { uri }
            | Action::Delete { uri, .. }
            | Action::RemoveDirIfEmpty { uri } => Some(uri),
            _ => None,
        }
    }

    /// The operation kind this primitive belongs to (hooks filter on it).
    pub fn kind(&self) -> OpKind {
        match self {
            Action::CreateDir { .. } => OpKind::CreateDir,
            Action::CreateFile { .. } => OpKind::CreateFile,
            Action::Copy { .. } => OpKind::Copy,
            Action::Move { .. } | Action::RemoveDirIfEmpty { .. } => OpKind::Move,
            Action::Trash { .. } => OpKind::Trash,
            Action::Delete { .. } => OpKind::DeletePermanently,
            Action::Restore { .. } | Action::RestoreBackup { .. } => OpKind::Restore,
        }
    }

    /// Puts a new item at its target (reported to the caller for selection).
    pub fn creates(&self) -> bool {
        matches!(
            self,
            Action::CreateDir { .. }
                | Action::CreateFile { .. }
                | Action::Copy { .. }
                | Action::Move { .. }
                | Action::Restore { .. }
        )
    }

    /// Removes or overwrites user data (circuit-breaker accounting).
    pub fn is_destructive(&self) -> bool {
        matches!(self, Action::Trash { .. } | Action::Delete { .. })
    }
}

/// How an existing target is moved aside before a `replace`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpReplaceMode")]
pub enum ReplaceMode {
    /// The provider's trash (restored on undo, or if the step fails).
    Trash,
    /// Files on providers without trash: a snapshot in the capped backup
    /// store under the data directory, then an atomic overwrite.
    Backup,
}

/// One step of a plan (or of an undo record).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpStep {
    pub id: u32,
    pub action: Action,
    pub is_dir: bool,
    /// Bytes this step transfers or affects (a whole subtree for
    /// server-side folder steps).
    #[ts(type = "number")]
    pub bytes: u64,
    /// Items this step covers (1, or a subtree's count).
    #[ts(type = "number")]
    pub items: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub replace: Option<ReplaceMode>,
    /// Precondition: the version (hex, as `VfsEntry.version`) the consumed
    /// item must still have. Set on undo steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expect_version: Option<String>,
    /// Journal this step's inverse (false for children of a folder this job
    /// created: trashing the folder undoes them).
    pub undo: bool,
}

impl OpStep {
    /// A one-item step for `action` that journals its inverse; the planner
    /// numbers it when it is pushed.
    pub fn new(action: Action) -> Self {
        OpStep {
            id: 0,
            action,
            is_dir: false,
            bytes: 0,
            items: 1,
            replace: None,
            expect_version: None,
            undo: true,
        }
    }
}

/// What a conflict is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpConflictKind")]
pub enum ConflictKind {
    /// The target exists (or another item of this plan takes its name).
    Exists,
    /// The source and the target are the same item (copy into its own folder).
    SameItem,
    /// Undo: the item changed since the operation.
    Changed,
    /// Undo: the item is gone.
    Missing,
}

/// Metadata shown in the conflict dialog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpItemInfo")]
pub struct ItemInfo {
    pub kind: EntryKind,
    #[ts(type = "number")]
    pub size: u64,
    #[ts(type = "number")]
    pub modified: i64,
    pub version: String,
}

impl From<&atomo_vfs::Entry> for ItemInfo {
    fn from(e: &atomo_vfs::Entry) -> Self {
        ItemInfo {
            kind: e.kind,
            size: e.size,
            modified: e.modified_ms,
            version: version_hex(e.version),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpConflict {
    /// Stable across re-plans: the target URI (undo: the item's URI). Key
    /// `resolutions` by it.
    pub id: String,
    pub kind: ConflictKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source: Option<String>,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_info: Option<ItemInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target_info: Option<ItemInfo>,
    /// The policies that make sense here (the dialog's buttons).
    pub allowed: Vec<ConflictPolicy>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpPlanTotals")]
pub struct PlanTotals {
    #[ts(type = "number")]
    pub items: u64,
    #[ts(type = "number")]
    pub bytes: u64,
    /// Items skipped by conflict resolutions.
    #[ts(type = "number")]
    pub skipped: u64,
}

/// What the plan removes or overwrites (checked against the confirmation
/// thresholds).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpDestructive")]
pub struct Destructive {
    /// Items trashed, deleted or overwritten (subtrees counted).
    #[ts(type = "number")]
    pub items: u64,
    #[ts(type = "number")]
    pub bytes: u64,
    /// Some effect is not undoable (`delete-permanently`).
    pub permanent: bool,
}

/// A plan: serializable, inspectable by hooks (as a summary), rendered by
/// previews (bulk rename's table is a plan).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OpPlan")]
pub struct Plan {
    pub id: String,
    pub kind: OpKind,
    pub description: String,
    pub steps: Vec<OpStep>,
    /// Unresolved conflicts; the plan can be applied only when empty.
    pub conflicts: Vec<OpConflict>,
    pub totals: PlanTotals,
    pub destructive: Destructive,
    /// Tree expansion hit its cap: totals are lower bounds.
    pub truncated: bool,
    pub undoable: bool,
}

/// Conflict resolutions for `ops.apply`: per conflict ID, plus a fallback
/// for all others ("apply to all").
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export, rename = "OpResolutions")]
pub struct Resolutions {
    #[ts(optional, as = "Option<BTreeMap<String, ConflictPolicy>>")]
    pub by_id: BTreeMap<String, ConflictPolicy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub all: Option<ConflictPolicy>,
}

impl Resolutions {
    pub fn get(&self, id: &str) -> Option<ConflictPolicy> {
        self.by_id
            .get(id)
            .copied()
            .or(self.all)
            .filter(|p| *p != ConflictPolicy::Ask)
    }

    pub fn merge(&mut self, other: Resolutions) {
        self.by_id.extend(other.by_id);
        if other.all.is_some() {
            self.all = other.all;
        }
    }
}
