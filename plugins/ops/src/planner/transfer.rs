//! Planning a copy or move of one item (recursively for folders that must be
//! streamed or merged).

use atomo_kernel::{KernelError, KernelResult};
use atomo_vfs::{uri, Capabilities, Entry, Url};

use super::builder::Builder;
use super::conflict::{Outcome, Taken};
use super::is_within;
use crate::model::{Action, ConflictPolicy, OpStep, Strategy};

type BoxFut<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TransferMode {
    Copy,
    Move,
}

impl TransferMode {
    fn verb(self) -> &'static str {
        match self {
            TransferMode::Copy => "copy",
            TransferMode::Move => "move",
        }
    }
}

/// The parts of a transfer shared by every item of a request.
#[derive(Debug, Clone, Copy)]
pub(super) struct Transfer {
    pub mode: TransferMode,
    pub policy: ConflictPolicy,
}

pub(super) fn invalid_target(msg: impl Into<String>) -> KernelError {
    KernelError::new("invalidTarget", msg)
}

impl Builder<'_> {
    /// Copy or move `src` into `dest_dir` as `name`. `parent_created`: the
    /// destination folder is created by this plan (so nothing in it exists
    /// yet, and trashing it undoes its children).
    pub(super) fn transfer<'b>(
        &'b mut self,
        t: Transfer,
        src: Url,
        entry: Entry,
        dest_dir: Url,
        name: String,
        parent_created: bool,
    ) -> BoxFut<'b, KernelResult<()>> {
        Box::pin(async move {
            self.check_cancel()?;
            let mv = t.mode == TransferMode::Move;
            let same_scheme = src.scheme() == dest_dir.scheme();
            let src_key = self.key(&src)?;
            if same_scheme && entry.is_dir() && is_within(&self.key(&dest_dir)?, &src_key) {
                return Err(invalid_target(format!(
                    "cannot {} {src} into itself",
                    t.mode.verb()
                )));
            }
            let dest = uri::join(&dest_dir, &name)?;
            let dest_key = self.key(&dest)?;
            let same_item = dest_key == src_key;
            if same_item && mv {
                return Err(invalid_target(format!("{src} is already in {dest_dir}")));
            }
            let existing = if same_item {
                Some(Some(entry.clone()))
            } else if self.reserved.contains(&dest_key) {
                Some(None)
            } else if parent_created {
                None
            } else {
                self.stat_opt(&dest).await?.map(Some)
            };
            let (dest, replace) = match existing {
                None => (dest, None),
                Some(existing) => {
                    let taken = Taken {
                        source: Some((&src, &entry)),
                        dest_dir: &dest_dir,
                        dest: dest.clone(),
                        existing,
                        same_item,
                        mergeable: true,
                    };
                    match self.resolve(taken, t.policy).await? {
                        Outcome::Done => return Ok(()),
                        Outcome::Place { dest, replace } => (dest, replace),
                        Outcome::Merge { child_policy } => {
                            let children = Transfer {
                                policy: child_policy,
                                ..t
                            };
                            return self.transfer_children(children, &src, &dest, false).await;
                        }
                    }
                }
            };
            self.reserved.insert(self.key(&dest)?);
            let caps = self.vfs().capabilities(&src)?;
            let is_dir = entry.is_dir();
            if mv && same_scheme && caps.contains(Capabilities::RENAME) {
                return self.push(OpStep {
                    is_dir,
                    bytes: entry.size,
                    replace,
                    ..OpStep::new(Action::Move {
                        from: src.to_string(),
                        to: dest.to_string(),
                        strategy: Strategy::Rename,
                    })
                });
            }
            if !mv && same_scheme && caps.contains(Capabilities::SERVER_SIDE_COPY) {
                let (items, bytes) = self.measure(&src, &entry).await?;
                return self.push(OpStep {
                    is_dir,
                    bytes,
                    items,
                    replace,
                    undo: !parent_created,
                    ..OpStep::new(Action::Copy {
                        from: src.to_string(),
                        to: dest.to_string(),
                        strategy: Strategy::ServerCopy,
                        recursive: is_dir,
                    })
                });
            }
            if is_dir {
                self.push(OpStep {
                    is_dir: true,
                    replace,
                    undo: mv || !parent_created,
                    ..OpStep::new(Action::CreateDir {
                        uri: dest.to_string(),
                        scaffold: mv || parent_created,
                    })
                })?;
                return self.transfer_children(t, &src, &dest, true).await;
            }
            let action = match t.mode {
                TransferMode::Move => Action::Move {
                    from: src.to_string(),
                    to: dest.to_string(),
                    strategy: Strategy::Stream,
                },
                TransferMode::Copy => Action::Copy {
                    from: src.to_string(),
                    to: dest.to_string(),
                    strategy: Strategy::Stream,
                    recursive: false,
                },
            };
            self.push(OpStep {
                bytes: entry.size,
                replace,
                undo: mv || !parent_created,
                ..OpStep::new(action)
            })
        })
    }

    /// Transfer every child of the folder `src` into `dest`; after a move,
    /// remove `src` if that emptied it.
    async fn transfer_children(
        &mut self,
        t: Transfer,
        src: &Url,
        dest: &Url,
        dest_created: bool,
    ) -> KernelResult<()> {
        for child in self.children(src).await? {
            let child_url = uri::join(src, &child.name)?;
            let name = child.name.to_string();
            self.transfer(t, child_url, child, dest.clone(), name, dest_created)
                .await?;
        }
        if t.mode == TransferMode::Move {
            self.push(OpStep {
                is_dir: true,
                items: 0,
                ..OpStep::new(Action::RemoveDirIfEmpty {
                    uri: src.to_string(),
                })
            })?;
        }
        Ok(())
    }
}
