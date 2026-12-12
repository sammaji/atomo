//! Republishes router changes as the coalesced `vfs.changed` kernel event.

use std::collections::BTreeMap;
use std::time::Duration;

use atomo_kernel::Kernel;
use atomo_protocol::{DirChange, VfsChangedEvent};
use tokio::sync::broadcast::{self, error::RecvError};

use crate::{ChangeKind, VfsChange};

/// Changes are gathered this long before one `vfs.changed` is published.
pub const CHANGE_COALESCE: Duration = Duration::from_millis(100);

#[derive(Default)]
struct DirAgg {
    kinds: Vec<ChangeKind>,
    names: Vec<String>,
    rescan: bool,
}

impl DirAgg {
    fn add(&mut self, c: VfsChange) {
        if !self.kinds.contains(&c.kind) {
            self.kinds.push(c.kind);
        }
        match c.name {
            None => self.rescan = true,
            Some(_) if self.rescan => {}
            Some(n) if self.names.len() < DirChange::MAX_NAMES => {
                if !self.names.iter().any(|x| **x == *n) {
                    self.names.push(n.into());
                }
            }
            Some(_) => self.rescan = true,
        }
    }
}

/// Forward router changes to the `vfs.changed` kernel event, one event per
/// [`CHANGE_COALESCE`] window, one record per directory.
pub(crate) async fn forward_changes(
    kernel: Kernel,
    plugin: String,
    mut rx: broadcast::Receiver<VfsChange>,
) {
    loop {
        let mut dirs: BTreeMap<String, DirAgg> = BTreeMap::new();
        let mut overflow = false;
        let mut take =
            |r: Result<VfsChange, RecvError>, dirs: &mut BTreeMap<String, DirAgg>| match r {
                Ok(c) => {
                    dirs.entry(c.dir.to_string()).or_default().add(c);
                    true
                }
                Err(RecvError::Lagged(_)) => {
                    overflow = true;
                    true
                }
                Err(RecvError::Closed) => false,
            };
        if !take(rx.recv().await, &mut dirs) {
            return;
        }
        let deadline = tokio::time::sleep(CHANGE_COALESCE);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                r = rx.recv() => if !take(r, &mut dirs) { break },
                _ = &mut deadline => break,
            }
        }
        let event = VfsChangedEvent {
            changes: dirs
                .into_iter()
                .map(|(uri, mut a)| {
                    a.kinds.sort();
                    if a.rescan {
                        a.names.clear();
                    }
                    DirChange {
                        uri,
                        kinds: a.kinds,
                        names: a.names,
                        rescan: a.rescan,
                    }
                })
                .collect(),
            overflow,
        };
        let payload = serde_json::to_value(event).expect("vfs.changed serializes");
        let _ = kernel.publish(&plugin, "vfs.changed", payload);
    }
}
