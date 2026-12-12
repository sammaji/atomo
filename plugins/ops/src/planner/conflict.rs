//! What to do when an item's target is taken: apply the resolution (or the
//! request's policy), or report a conflict the user must resolve.

use atomo_kernel::KernelResult;
use atomo_vfs::{uri, Entry, Url};

use super::builder::Builder;
use crate::model::{ConflictKind, ConflictPolicy, ItemInfo, OpConflict, ReplaceMode};

/// The decision for one taken target.
pub(super) enum Outcome {
    /// Place the item at `dest`, moving the existing one aside if `replace`.
    Place {
        dest: Url,
        replace: Option<ReplaceMode>,
    },
    /// Folder onto folder: transfer the children with `child_policy`.
    Merge { child_policy: ConflictPolicy },
    /// Nothing to place: skipped, or reported as a conflict.
    Done,
}

/// A target that is already taken.
pub(super) struct Taken<'s> {
    /// The incoming item, if any (creating a new item has none).
    pub source: Option<(&'s Url, &'s Entry)>,
    pub dest_dir: &'s Url,
    pub dest: Url,
    /// `None` when another step of this plan reserved the name.
    pub existing: Option<Entry>,
    /// The source and the target are the same item.
    pub same_item: bool,
    /// Folders may merge (copy and move; not rename or create).
    pub mergeable: bool,
}

impl Taken<'_> {
    fn both_dirs(&self) -> bool {
        self.mergeable
            && self.existing.as_ref().is_some_and(|e| e.is_dir())
            && self.source.is_some_and(|(_, e)| e.is_dir())
    }

    /// The policies that make sense here (the conflict dialog's buttons).
    fn allowed(&self) -> Vec<ConflictPolicy> {
        use ConflictPolicy::*;
        if self.same_item || self.existing.is_none() {
            vec![Skip, KeepBoth]
        } else if self.both_dirs() {
            vec![Skip, Replace, KeepBoth, ReplaceIfNewer, MergeFolders]
        } else if self.source.is_some() {
            vec![Skip, Replace, KeepBoth, ReplaceIfNewer]
        } else {
            vec![Skip, KeepBoth]
        }
    }
}

impl Builder<'_> {
    pub(super) async fn resolve(
        &mut self,
        taken: Taken<'_>,
        policy: ConflictPolicy,
    ) -> KernelResult<Outcome> {
        let allowed = taken.allowed();
        let both_dirs = taken.both_dirs();
        let id = taken.dest.to_string();
        let chosen = self.ctx.resolutions.get(&id).unwrap_or(policy);
        let effective = if allowed.contains(&chosen) {
            chosen
        } else {
            ConflictPolicy::Ask
        };
        let Taken {
            source,
            dest_dir,
            dest,
            existing,
            same_item,
            ..
        } = taken;
        let src_is_dir = source
            .map(|(_, e)| e.is_dir())
            .unwrap_or_else(|| existing.as_ref().is_some_and(|e| e.is_dir()));
        match effective {
            ConflictPolicy::Ask => {
                self.conflicts.push(OpConflict {
                    id,
                    kind: if same_item {
                        ConflictKind::SameItem
                    } else {
                        ConflictKind::Exists
                    },
                    source: source.map(|(u, _)| u.to_string()),
                    target: dest.to_string(),
                    source_info: source.map(|(_, e)| ItemInfo::from(e)),
                    target_info: existing.as_ref().map(ItemInfo::from),
                    allowed,
                });
                Ok(Outcome::Done)
            }
            ConflictPolicy::Skip => {
                self.totals.skipped += 1;
                Ok(Outcome::Done)
            }
            ConflictPolicy::KeepBoth => {
                let name = uri::file_name(&dest).unwrap_or_default();
                let free = self.free_name(dest_dir, &name, src_is_dir, true).await?;
                Ok(Outcome::Place {
                    dest: uri::join(dest_dir, &free)?,
                    replace: None,
                })
            }
            ConflictPolicy::MergeFolders => Ok(Outcome::Merge {
                child_policy: policy,
            }),
            ConflictPolicy::ReplaceIfNewer if both_dirs => Ok(Outcome::Merge {
                child_policy: ConflictPolicy::ReplaceIfNewer,
            }),
            ConflictPolicy::ReplaceIfNewer | ConflictPolicy::Replace => {
                // `allowed` only offers these when the target exists.
                let existing = existing.expect("replace is only allowed for an existing target");
                let newer = source.is_some_and(|(_, e)| e.modified_ms > existing.modified_ms);
                if effective == ConflictPolicy::ReplaceIfNewer && !newer {
                    self.totals.skipped += 1;
                    return Ok(Outcome::Done);
                }
                let mode = self.replace_mode(&dest, existing.is_dir())?;
                let (items, bytes) = self.measure(&dest, &existing).await?;
                self.destructive.items += items;
                self.destructive.bytes += bytes;
                Ok(Outcome::Place {
                    dest,
                    replace: Some(mode),
                })
            }
        }
    }
}
