//! Planning each kind of request.

use std::collections::HashSet;

use atomo_kernel::{KernelError, KernelResult};
use atomo_vfs::{uri, Capabilities, Url, Vfs, VfsError};

use super::builder::Builder;
use super::conflict::{Outcome, Taken};
use super::transfer::{invalid_target, Transfer, TransferMode};
use super::{confirmation_required, DEFAULT_FILE_NAME, DEFAULT_FOLDER_NAME};
use crate::model::{
    Action, ConflictKind, ConflictPolicy, ItemInfo, OpConflict, OpKind, OpRequest, OpStep,
    Strategy, TrashRef,
};

/// Drop sources that are inside other sources (they move with them) and
/// duplicates.
fn top_level(vfs: &Vfs, sources: &[String]) -> KernelResult<Vec<Url>> {
    let mut keyed: Vec<(String, Url)> = Vec::new();
    for s in sources {
        let u = vfs.canonicalize(s)?;
        keyed.push((vfs.key(&u)?, u));
    }
    let keys: HashSet<String> = keyed.iter().map(|(k, _)| k.clone()).collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (k, u) in keyed {
        let mut covered = false;
        let mut at = uri::parent(&u);
        while let Some(p) = at {
            if keys.contains(&vfs.key(&p)?) {
                covered = true;
                break;
            }
            at = uri::parent(&p);
        }
        if !covered && seen.insert(k) {
            out.push(u);
        }
    }
    Ok(out)
}

fn require_sources(req: &OpRequest) -> KernelResult<()> {
    if req.sources.is_empty() {
        return Err(KernelError::invalid_params(format!(
            "{} needs at least one item",
            req.kind.name()
        )));
    }
    Ok(())
}

async fn target_dir(vfs: &Vfs, req: &OpRequest) -> KernelResult<Url> {
    let t = req.target.as_deref().ok_or_else(|| {
        KernelError::invalid_params(format!("{} needs a target folder", req.kind.name()))
    })?;
    let url = vfs.canonicalize(t)?;
    let e = vfs.stat(&url).await?;
    if !e.is_navigable() {
        return Err(VfsError::NotADirectory(url.to_string()).into());
    }
    Ok(url)
}

/// Refuse at plan time to remove anything from a read-only location (such
/// as an archive), instead of copying first and failing on the delete.
fn require_writable(vfs: &Vfs, src: &Url, what: &str) -> KernelResult<()> {
    if vfs.capabilities(src)?.contains(Capabilities::WRITE) {
        return Ok(());
    }
    Err(VfsError::Unsupported(format!(
        "cannot {what} {src}: the location is read-only (copy instead)"
    ))
    .into())
}

pub(super) async fn transfer(b: &mut Builder<'_>, req: &OpRequest) -> KernelResult<()> {
    let vfs = b.vfs();
    require_sources(req)?;
    let dest_dir = target_dir(vfs, req).await?;
    let mode = if req.kind == OpKind::Move {
        TransferMode::Move
    } else {
        TransferMode::Copy
    };
    let t = Transfer {
        mode,
        policy: req.options.conflict,
    };
    for src in top_level(vfs, &req.sources)? {
        if mode == TransferMode::Move {
            require_writable(vfs, &src, "move out of")?;
        }
        let entry = vfs.stat(&src).await?;
        let name =
            uri::file_name(&src).ok_or_else(|| invalid_target(format!("{src} is a root")))?;
        b.transfer(t, src, entry, dest_dir.clone(), name, false)
            .await?;
    }
    Ok(())
}

/// The new names, one per source: `options.names`, or for a single item a
/// `target` that is the new name (or a URI whose last segment is).
fn new_names(vfs: &Vfs, req: &OpRequest) -> KernelResult<Vec<String>> {
    let names: Vec<String> = if req.options.names.is_empty() {
        match (&req.target, req.sources.len()) {
            (Some(t), 1) => vec![match vfs.canonicalize(t) {
                Ok(u) if t.contains(':') => uri::file_name(&u).unwrap_or_default(),
                _ => t.clone(),
            }],
            _ => {
                return Err(KernelError::invalid_params(
                    "rename needs options.names (one per item)",
                ))
            }
        }
    } else {
        req.options.names.clone()
    };
    if names.len() != req.sources.len() {
        return Err(KernelError::invalid_params(
            "rename needs exactly one new name per item",
        ));
    }
    Ok(names)
}

pub(super) async fn rename(b: &mut Builder<'_>, req: &OpRequest) -> KernelResult<()> {
    let vfs = b.vfs();
    require_sources(req)?;
    let names = new_names(vfs, req)?;
    for (s, new_name) in req.sources.iter().zip(&names) {
        let src = vfs.canonicalize(s)?;
        let entry = vfs.stat(&src).await?;
        let parent = uri::parent(&src)
            .ok_or_else(|| invalid_target(format!("cannot rename the root {src}")))?;
        let dest = uri::join(&parent, new_name)?;
        if dest == src {
            b.totals.skipped += 1;
            continue;
        }
        let dest_key = b.key(&dest)?;
        let existing = if vfs.same(&dest, &src) {
            None // a case-only rename of the same entry
        } else if b.reserved.contains(&dest_key) {
            Some(None)
        } else {
            b.stat_opt(&dest).await?.map(Some)
        };
        let (dest, replace) = match existing {
            None => (dest, None),
            Some(existing) => {
                let taken = Taken {
                    source: Some((&src, &entry)),
                    dest_dir: &parent,
                    dest,
                    existing,
                    same_item: false,
                    mergeable: false,
                };
                match b.resolve(taken, req.options.conflict).await? {
                    Outcome::Place { dest, replace } => (dest, replace),
                    _ => continue,
                }
            }
        };
        b.reserved.insert(b.key(&dest)?);
        b.push(OpStep {
            is_dir: entry.is_dir(),
            bytes: entry.size,
            replace,
            ..OpStep::new(Action::Move {
                from: src.to_string(),
                to: dest.to_string(),
                strategy: Strategy::Rename,
            })
        })?;
    }
    Ok(())
}

/// Plan a new folder or file. Returns the description with the final name,
/// or `None` if the name was taken and nothing will be created.
pub(super) async fn create(b: &mut Builder<'_>, req: &OpRequest) -> KernelResult<Option<String>> {
    let parent = target_dir(b.vfs(), req).await?;
    let dir = req.kind == OpKind::CreateDir;
    let template = match (&req.options.template, dir) {
        (Some(t), false) => Some(
            (b.ctx.templates)(t)
                .ok_or_else(|| KernelError::not_found(format!("no file template `{t}`")))?,
        ),
        _ => None,
    };
    let (name, explicit) = match req.options.names.first() {
        Some(n) => (n.clone(), true),
        None => {
            let default = match (&template, dir) {
                (_, true) => DEFAULT_FOLDER_NAME.to_owned(),
                (Some(t), false) => t.name.clone(),
                (None, false) => DEFAULT_FILE_NAME.to_owned(),
            };
            (b.free_name(&parent, &default, dir, false).await?, false)
        }
    };
    let mut dest = uri::join(&parent, &name)?;
    if explicit {
        if let Some(existing) = b.stat_opt(&dest).await? {
            let taken = Taken {
                source: None,
                dest_dir: &parent,
                dest: dest.clone(),
                existing: Some(existing),
                same_item: false,
                mergeable: false,
            };
            match b.resolve(taken, req.options.conflict).await? {
                Outcome::Place { dest: d, .. } => dest = d,
                _ => return Ok(None),
            }
        }
    }
    let shown = uri::file_name(&dest).unwrap_or(name);
    let action = if dir {
        Action::CreateDir {
            uri: dest.to_string(),
            scaffold: false,
        }
    } else {
        Action::CreateFile {
            uri: dest.to_string(),
            content: template
                .map(|t| t.content)
                .or_else(|| req.options.content.clone())
                .filter(|c| !c.is_empty()),
        }
    };
    b.push(OpStep {
        is_dir: dir,
        ..OpStep::new(action)
    })?;
    Ok(Some(if dir {
        format!("New Folder “{shown}”")
    } else {
        format!("New File “{shown}”")
    }))
}

/// Trash or delete permanently.
pub(super) async fn remove(b: &mut Builder<'_>, req: &OpRequest) -> KernelResult<()> {
    let vfs = b.vfs();
    require_sources(req)?;
    let permanent = req.kind == OpKind::DeletePermanently;
    if permanent && !req.options.confirmed {
        return Err(confirmation_required());
    }
    for src in top_level(vfs, &req.sources)? {
        if uri::parent(&src).is_none() {
            return Err(invalid_target(format!("cannot remove the root {src}")));
        }
        // Trash never falls back to deleting: that must be the user's choice.
        if !permanent && !vfs.capabilities(&src)?.contains(Capabilities::TRASH) {
            return Err(VfsError::Unsupported(format!(
                "{src}: this location has no trash; use Delete Permanently"
            ))
            .into());
        }
        let entry = vfs.stat(&src).await?;
        let (items, bytes) = b.measure(&src, &entry).await?;
        let action = if permanent {
            Action::Delete {
                uri: src.to_string(),
                recursive: entry.is_dir(),
            }
        } else {
            Action::Trash {
                uri: src.to_string(),
            }
        };
        b.push(OpStep {
            is_dir: entry.is_dir(),
            bytes,
            items,
            undo: !permanent,
            ..OpStep::new(action)
        })?;
    }
    Ok(())
}

/// Put trashed items back where they were.
pub(super) async fn restore(b: &mut Builder<'_>, req: &OpRequest) -> KernelResult<()> {
    if req.options.records.is_empty() {
        return Err(KernelError::invalid_params(
            "restore needs options.records (the trashed items)",
        ));
    }
    for record in &req.options.records {
        let original = b.vfs().canonicalize(&record.original)?;
        if let Some(existing) = b.stat_opt(&original).await? {
            // Only `skip` applies: a restore puts the item where it was.
            let id = original.to_string();
            if b.ctx.resolutions.get(&id).is_some() || req.options.conflict == ConflictPolicy::Skip
            {
                b.totals.skipped += 1;
            } else {
                b.conflicts.push(OpConflict {
                    id,
                    kind: ConflictKind::Exists,
                    source: None,
                    target: original.to_string(),
                    source_info: None,
                    target_info: Some(ItemInfo::from(&existing)),
                    allowed: vec![ConflictPolicy::Skip],
                });
            }
            continue;
        }
        b.push(OpStep::new(Action::Restore {
            record: TrashRef {
                original: original.to_string(),
                ..record.clone()
            },
        }))?;
    }
    Ok(())
}
