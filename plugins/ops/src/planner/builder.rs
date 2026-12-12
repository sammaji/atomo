//! The plan under construction: steps, conflicts and totals, plus the file
//! system queries the planner needs (stat, list, free names).

use std::collections::HashSet;

use atomo_kernel::{KernelError, KernelResult};
use atomo_vfs::{uri, Capabilities, Entry, Url, Vfs, VfsError};

use super::{PlanCtx, STEP_CAP, WALK_CAP};
use crate::model::{
    Action, Destructive, OpConflict, OpKind, OpStep, Plan, PlanTotals, ReplaceMode,
};

pub(super) struct Builder<'a> {
    pub ctx: &'a PlanCtx<'a>,
    pub steps: Vec<OpStep>,
    pub conflicts: Vec<OpConflict>,
    pub totals: PlanTotals,
    pub destructive: Destructive,
    truncated: bool,
    walked: u64,
    /// Keys of targets this plan creates (two sources with one name collide).
    pub reserved: HashSet<String>,
    undoable: bool,
}

impl<'a> Builder<'a> {
    pub fn new(ctx: &'a PlanCtx<'a>) -> Self {
        Builder {
            ctx,
            steps: Vec::new(),
            conflicts: Vec::new(),
            totals: PlanTotals::default(),
            destructive: Destructive::default(),
            truncated: false,
            walked: 0,
            reserved: HashSet::new(),
            undoable: true,
        }
    }

    pub fn vfs(&self) -> &'a Vfs {
        self.ctx.vfs
    }

    pub fn check_cancel(&self) -> KernelResult<()> {
        if self.ctx.cancel.is_cancelled() {
            Err(VfsError::Cancelled.into())
        } else {
            Ok(())
        }
    }

    /// Append a step (numbered here) and add it to the totals.
    pub fn push(&mut self, mut step: OpStep) -> KernelResult<()> {
        if self.steps.len() >= STEP_CAP {
            return Err(KernelError::new(
                "tooLarge",
                format!("the operation is too large (more than {STEP_CAP} steps)"),
            ));
        }
        self.totals.items += step.items;
        self.totals.bytes += step.bytes;
        if step.action.is_destructive() {
            self.destructive.items += step.items;
            self.destructive.bytes += step.bytes;
        }
        if matches!(step.action, Action::Delete { .. }) {
            self.destructive.permanent = true;
            self.undoable = false;
        }
        step.id = self.steps.len() as u32;
        self.steps.push(step);
        (self.ctx.progress)(self.totals.items);
        Ok(())
    }

    pub fn key(&self, u: &Url) -> KernelResult<String> {
        Ok(self.vfs().key(u)?)
    }

    pub async fn stat_opt(&self, u: &Url) -> KernelResult<Option<Entry>> {
        match self.vfs().stat(u).await {
            Ok(e) => Ok(Some(e)),
            Err(VfsError::NotFound(_)) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// `(items, bytes)` of `entry` at `u`, a folder's whole subtree included.
    pub async fn measure(&mut self, u: &Url, entry: &Entry) -> KernelResult<(u64, u64)> {
        if entry.is_dir() {
            let (items, bytes) = self.count_tree(u).await?;
            Ok((items + 1, bytes))
        } else {
            Ok((1, entry.size))
        }
    }

    /// Items and bytes below `dir` (not counting it).
    async fn count_tree(&mut self, dir: &Url) -> KernelResult<(u64, u64)> {
        let (mut items, mut bytes) = (0u64, 0u64);
        let mut stack = vec![dir.clone()];
        while let Some(d) = stack.pop() {
            self.check_cancel()?;
            let mut rx = self.vfs().list(&d, self.ctx.cancel.child_token())?;
            while let Some(batch) = rx.recv().await {
                let batch = batch?;
                for e in &batch.entries {
                    items += 1;
                    bytes += e.size;
                    if e.is_dir() {
                        stack.push(uri::join(&d, &e.name)?);
                    }
                }
                self.walked += batch.entries.len() as u64;
                (self.ctx.progress)(self.totals.items + items);
                if self.walked >= WALK_CAP {
                    self.truncated = true;
                    return Ok((items, bytes));
                }
                if batch.done {
                    break;
                }
            }
        }
        Ok((items, bytes))
    }

    /// Children of `dir`, sorted by name.
    pub async fn children(&self, dir: &Url) -> KernelResult<Vec<Entry>> {
        self.check_cancel()?;
        let mut all = self.vfs().list_all(dir).await?;
        all.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(all)
    }

    /// The name is free in this plan and on disk.
    async fn is_free(&self, dir: &Url, name: &str) -> KernelResult<bool> {
        let u = uri::join(dir, name)?;
        Ok(!self.reserved.contains(&self.key(&u)?) && self.stat_opt(&u).await?.is_none())
    }

    /// A free Finder-style name in `dir`: `name`, `name 2`, `name 3`…
    /// (`stem 2.ext` for files). `skip_self` starts at 2.
    pub async fn free_name(
        &self,
        dir: &Url,
        name: &str,
        is_dir: bool,
        skip_self: bool,
    ) -> KernelResult<String> {
        let (stem, ext) = match name.rfind('.') {
            Some(i) if !is_dir && i > 0 => (&name[..i], &name[i..]),
            _ => (name, ""),
        };
        // `a 2` → base `a`, so the next copy of `a 2` is `a 3`.
        let (base, mut n) = match stem.rsplit_once(' ') {
            Some((b, num))
                if !b.is_empty() && !num.is_empty() && num.bytes().all(|c| c.is_ascii_digit()) =>
            {
                (b, num.parse::<u64>().unwrap_or(1) + 1)
            }
            _ => (stem, 2),
        };
        if !skip_self && self.is_free(dir, name).await? {
            return Ok(name.to_owned());
        }
        for _ in 0..10_000 {
            let candidate = format!("{base} {n}{ext}");
            if self.is_free(dir, &candidate).await? {
                return Ok(candidate);
            }
            n += 1;
        }
        Err(KernelError::new(
            "alreadyExists",
            format!("could not find a free name for {name} in {dir}"),
        ))
    }

    /// How an existing target is moved aside so `replace` stays undoable.
    pub fn replace_mode(&self, dest: &Url, existing_is_dir: bool) -> KernelResult<ReplaceMode> {
        let caps = self.vfs().capabilities(dest)?;
        if caps.contains(Capabilities::TRASH) {
            Ok(ReplaceMode::Trash)
        } else if !existing_is_dir {
            Ok(ReplaceMode::Backup)
        } else {
            Err(VfsError::Unsupported(format!(
                "cannot replace the folder {dest}: its location has no trash"
            ))
            .into())
        }
    }

    pub fn finish(self, id: String, kind: OpKind, description: String) -> Plan {
        Plan {
            id,
            kind,
            description,
            steps: self.steps,
            conflicts: self.conflicts,
            totals: self.totals,
            destructive: self.destructive,
            truncated: self.truncated,
            undoable: self.undoable,
        }
    }
}
