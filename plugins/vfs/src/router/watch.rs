//! Reference-counted directory watches.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use url::Url;

use crate::provider::{ChangeSink, WatchGuard};
use crate::{Capabilities, Vfs, VfsResult};

pub(super) type Watches = Arc<Mutex<HashMap<Arc<str>, WatchSlot>>>;

pub(super) struct WatchSlot {
    count: usize,
    /// `None` for providers without native watching: router-originated
    /// changes still flow for them.
    _guard: Option<WatchGuard>,
}

impl Vfs {
    /// Watch the direct children of `dir` while the token lives. Watches are
    /// reference-counted per directory key: the provider is asked once, and
    /// stops when the last token drops. For providers without native watching
    /// this still succeeds; only router-originated changes are reported.
    pub fn watch(&self, dir: impl AsRef<str>) -> VfsResult<WatchToken> {
        let (p, url) = self.resolve(dir.as_ref())?;
        let key = self.key_of(&url);
        let mut watches = self.watches.lock();
        if let Some(slot) = watches.get_mut(&key) {
            slot.count += 1;
        } else {
            let guard = if p.capabilities().contains(Capabilities::WATCH) {
                let sink = ChangeSink {
                    dir: url.clone(),
                    key: key.clone(),
                    tx: self.changes.clone(),
                };
                Some(p.watch(&url, sink)?)
            } else {
                None
            };
            watches.insert(
                key.clone(),
                WatchSlot {
                    count: 1,
                    _guard: guard,
                },
            );
        }
        Ok(WatchToken {
            dir: url,
            key,
            watches: self.watches.clone(),
        })
    }

    /// Number of directories currently watched (diagnostics, tests).
    pub fn watched_dirs(&self) -> usize {
        self.watches.lock().len()
    }
}

/// A watch registration ([`Vfs::watch`]); dropping it releases the watch.
pub struct WatchToken {
    dir: Url,
    key: Arc<str>,
    watches: Watches,
}

impl WatchToken {
    pub fn dir(&self) -> &Url {
        &self.dir
    }

    /// The key that this directory's [`VfsChange`]s carry.
    pub fn key(&self) -> &Arc<str> {
        &self.key
    }
}

impl Drop for WatchToken {
    fn drop(&mut self) {
        let released = {
            let mut watches = self.watches.lock();
            match watches.get_mut(&self.key) {
                Some(slot) if slot.count > 1 => {
                    slot.count -= 1;
                    None
                }
                Some(_) => watches.remove(&self.key),
                None => None,
            }
        };
        // The provider guard drops outside the lock (it may block briefly).
        drop(released);
    }
}
