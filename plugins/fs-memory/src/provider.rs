//! The [`Provider`] implementation.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use atomo_vfs::{
    Batch, BatchSender, BoxFuture, Capabilities, ChangeKind, ChangeSink, CopyOptions, DiskUsage,
    Entry, FileReader, FileWriter, Provider, TrashRecord, Url, VfsError, VfsResult, WatchGuard,
    WriteMode, WriteOptions, BATCH_SIZE, FIRST_BATCH_SIZE,
};
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use crate::io::{MemReader, MemWriter};
use crate::tree::{
    check_parent_writable, check_tree_writable, children_mut, display, lookup, now_ms, split_last,
    Kind, Node, State, Trashed, Watcher,
};
use crate::{MemFs, CAPACITY};

struct WatchRegistration {
    state: Weak<Mutex<State>>,
    dir: Vec<String>,
    id: u64,
}

impl Drop for WatchRegistration {
    fn drop(&mut self) {
        if let Some(state) = self.state.upgrade() {
            let mut st = state.lock();
            if let Some(list) = st.watchers.get_mut(&self.dir) {
                list.retain(|w| w.id != self.id);
                if list.is_empty() {
                    st.watchers.remove(&self.dir);
                }
            }
        }
    }
}

fn ready<'a, T: Send + 'a>(r: VfsResult<T>) -> BoxFuture<'a, VfsResult<T>> {
    Box::pin(std::future::ready(r))
}

impl Provider for MemFs {
    fn scheme(&self) -> &'static str {
        self.scheme
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::WRITE
            | Capabilities::RENAME
            | Capabilities::SERVER_SIDE_COPY
            | Capabilities::WATCH
            | Capabilities::RANDOM_ACCESS
            | Capabilities::TRASH
            | Capabilities::SYMLINKS
            | Capabilities::DISK_USAGE
    }

    fn list(&self, dir: &Url, tx: BatchSender, cancel: CancellationToken) {
        let fs = self.clone();
        let path = self.path(dir);
        tokio::spawn(async move {
            let path = match path.and_then(|p| fs.with(&[&p], |_, _| Ok(p.clone()))) {
                Ok(p) => p,
                Err(e) => {
                    let _ = tx.send(Err(e)).await;
                    return;
                }
            };
            let mut after: Option<String> = None;
            let mut size = FIRST_BATCH_SIZE;
            loop {
                if cancel.is_cancelled() {
                    return;
                }
                let (entries, done) = match fs.list_page(&path, after.as_deref(), size) {
                    Ok(page) => page,
                    Err(e) => {
                        let _ = tx.send(Err(e)).await;
                        return;
                    }
                };
                after = entries.last().map(|e| e.name.to_string());
                if tx.send(Ok(Batch { entries, done })).await.is_err() || done {
                    return;
                }
                size = BATCH_SIZE;
            }
        });
    }

    fn stat<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Entry>> {
        ready(
            self.path(uri)
                .and_then(|p| self.with(&[&p], |st, _| Self::entry_at(st, &p))),
        )
    }

    fn read_link<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<String>> {
        ready(self.path(uri).and_then(|p| {
            self.with(&[&p], |st, _| match &lookup(st, &p)?.kind {
                Kind::Symlink(t) => Ok(t.clone()),
                _ => Err(VfsError::Io(format!("{} is not a symlink", display(&p)))),
            })
        }))
    }

    fn open_reader<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Box<dyn FileReader>>> {
        ready(self.path(uri).and_then(|p| {
            self.with(&[&p], |st, _| {
                let n = lookup(st, &p)?;
                match &n.kind {
                    Kind::File(data) => Ok(Box::new(MemReader {
                        entry: Self::entry(p.last().map_or("", |s| s.as_str()), n),
                        data: data.clone(),
                    }) as Box<dyn FileReader>),
                    Kind::Dir(_) => Err(VfsError::IsADirectory(display(&p))),
                    Kind::Symlink(_) => {
                        Err(VfsError::unsupported("reading through a mem:// symlink"))
                    }
                }
            })
        }))
    }

    fn open_writer<'a>(
        &'a self,
        uri: &'a Url,
        options: WriteOptions,
    ) -> BoxFuture<'a, VfsResult<Box<dyn FileWriter>>> {
        ready(self.path(uri).and_then(|p| {
            self.with(&[&p], |st, _| {
                let (_, parent) = split_last(&p)?;
                check_parent_writable(st, parent)?;
                match lookup(st, &p) {
                    Ok(_) if options.mode == WriteMode::CreateNew => {
                        Err(VfsError::AlreadyExists(display(&p)))
                    }
                    Ok(Node {
                        kind: Kind::Dir(_), ..
                    }) => Err(VfsError::IsADirectory(display(&p))),
                    Ok(n) if n.readonly => Err(VfsError::PermissionDenied(display(&p))),
                    _ => Ok(()),
                }
            })?;
            Ok(Box::new(MemWriter {
                fs: self.clone(),
                path: p,
                mode: options.mode,
                buf: Vec::new(),
            }) as Box<dyn FileWriter>)
        }))
    }

    fn create_dir<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Entry>> {
        ready(self.path(uri).and_then(|p| {
            self.with(&[&p], |st, notes| {
                let (name, parent) = split_last(&p)?;
                check_parent_writable(st, parent)?;
                let node = self.node(Kind::Dir(BTreeMap::new()));
                let dir = children_mut(st, parent)?;
                if dir.contains_key(name) {
                    return Err(VfsError::AlreadyExists(display(&p)));
                }
                let entry = Self::entry(name, &node);
                dir.insert(name.clone(), node);
                notes.push((parent.to_vec(), name.clone(), ChangeKind::Created));
                Ok(entry)
            })
        }))
    }

    fn rename<'a>(
        &'a self,
        from: &'a Url,
        to: &'a Url,
        overwrite: bool,
    ) -> BoxFuture<'a, VfsResult<Entry>> {
        let r = self
            .path(from)
            .and_then(|f| self.path(to).map(|t| (f, t)))
            .and_then(|(f, t)| {
                self.with(&[&f, &t], |st, notes| {
                    let (from_name, from_parent) = split_last(&f)?;
                    let (to_name, to_parent) = split_last(&t)?;
                    let src = lookup(st, &f)?;
                    check_tree_writable(src, &f)?;
                    check_parent_writable(st, from_parent)?;
                    check_parent_writable(st, to_parent)?;
                    if f == t {
                        return Self::entry_at(st, &t);
                    }
                    if t.starts_with(&f) {
                        return Err(VfsError::InvalidUri(format!(
                            "cannot put {} inside itself ({})",
                            display(&f),
                            display(&t)
                        )));
                    }
                    let src_is_dir = matches!(src.kind, Kind::Dir(_));
                    if let Ok(existing) = lookup(st, &t) {
                        if !overwrite {
                            return Err(VfsError::AlreadyExists(display(&t)));
                        }
                        check_tree_writable(existing, &t)?;
                        match (&existing.kind, src_is_dir) {
                            (Kind::Dir(c), true) if !c.is_empty() => {
                                return Err(VfsError::NotEmpty(display(&t)))
                            }
                            (Kind::Dir(_), false) => {
                                return Err(VfsError::IsADirectory(display(&t)))
                            }
                            (Kind::File(_) | Kind::Symlink(_), true) => {
                                return Err(VfsError::NotADirectory(display(&t)))
                            }
                            _ => {}
                        }
                    }
                    let node = children_mut(st, from_parent)?
                        .remove(from_name)
                        .expect("looked up");
                    let entry = Self::entry(to_name, &node);
                    children_mut(st, to_parent)?.insert(to_name.clone(), node);
                    notes.push((from_parent.to_vec(), from_name.clone(), ChangeKind::Removed));
                    notes.push((to_parent.to_vec(), to_name.clone(), ChangeKind::Created));
                    Ok(entry)
                })
            });
        ready(r)
    }

    fn delete<'a>(
        &'a self,
        uri: &'a Url,
        recursive: bool,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, VfsResult<()>> {
        ready(self.path(uri).and_then(|p| {
            self.with(&[&p], |st, notes| {
                let (name, parent) = split_last(&p)?;
                let n = lookup(st, &p)?;
                check_tree_writable(n, &p)?;
                if let Kind::Dir(c) = &n.kind {
                    if !c.is_empty() && !recursive {
                        return Err(VfsError::NotEmpty(display(&p)));
                    }
                }
                check_parent_writable(st, parent)?;
                children_mut(st, parent)?.remove(name);
                notes.push((parent.to_vec(), name.clone(), ChangeKind::Removed));
                Ok(())
            })
        }))
    }

    fn trash<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<TrashRecord>> {
        ready(self.path(uri).and_then(|p| {
            self.with(&[&p], |st, notes| {
                let (name, parent) = split_last(&p)?;
                check_tree_writable(lookup(st, &p)?, &p)?;
                check_parent_writable(st, parent)?;
                let node = children_mut(st, parent)?.remove(name).expect("looked up");
                let id = self.counter.fetch_add(1, Ordering::Relaxed);
                st.trash.insert(
                    id,
                    Trashed {
                        path: p.clone(),
                        node,
                    },
                );
                notes.push((parent.to_vec(), name.clone(), ChangeKind::Removed));
                Ok(TrashRecord {
                    original: uri.to_string(),
                    token: id.to_string(),
                    trashed_ms: now_ms(),
                })
            })
        }))
    }

    fn restore<'a>(&'a self, record: &'a TrashRecord) -> BoxFuture<'a, VfsResult<Entry>> {
        let r = atomo_vfs::uri::canonicalize(&record.original)
            .and_then(|u| self.path(&u))
            .and_then(|p| {
                self.with(&[&p], |st, notes| {
                    let id: u64 = record
                        .token
                        .parse()
                        .map_err(|_| VfsError::NotFound(format!("trash item {}", record.token)))?;
                    let t = st
                        .trash
                        .get(&id)
                        .ok_or_else(|| VfsError::NotFound(display(&p)))?;
                    if t.path != p {
                        return Err(VfsError::NotFound(format!(
                            "{} was trashed from elsewhere",
                            display(&p)
                        )));
                    }
                    let (name, parent) = split_last(&p)?;
                    check_parent_writable(st, parent)?;
                    if children_mut(st, parent)?.contains_key(name) {
                        return Err(VfsError::AlreadyExists(display(&p)));
                    }
                    let t = st.trash.remove(&id).expect("checked");
                    let entry = Self::entry(name, &t.node);
                    children_mut(st, parent)?.insert(name.clone(), t.node);
                    notes.push((parent.to_vec(), name.clone(), ChangeKind::Created));
                    Ok(entry)
                })
            });
        ready(r)
    }

    fn copy<'a>(
        &'a self,
        from: &'a Url,
        to: &'a Url,
        options: CopyOptions,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, VfsResult<Entry>> {
        let r = self
            .path(from)
            .and_then(|f| self.path(to).map(|t| (f, t)))
            .and_then(|(f, t)| {
                self.with(&[&f, &t], |st, notes| {
                    let (to_name, to_parent) = split_last(&t)?;
                    let src = lookup(st, &f)?.clone();
                    let src_is_dir = matches!(src.kind, Kind::Dir(_));
                    if src_is_dir && !options.recursive {
                        return Err(VfsError::IsADirectory(display(&f)));
                    }
                    if t.starts_with(&f) {
                        return Err(VfsError::InvalidUri(format!(
                            "cannot put {} inside itself ({})",
                            display(&f),
                            display(&t)
                        )));
                    }
                    check_parent_writable(st, to_parent)?;
                    if let Ok(existing) = lookup(st, &t) {
                        if src_is_dir || !options.overwrite {
                            return Err(VfsError::AlreadyExists(display(&t)));
                        }
                        if matches!(existing.kind, Kind::Dir(_)) {
                            return Err(VfsError::IsADirectory(display(&t)));
                        }
                        check_tree_writable(existing, &t)?;
                    }
                    let mut node = self.fresh(src);
                    node.created_ms = node.modified_ms;
                    node.readonly = false;
                    let entry = Self::entry(to_name, &node);
                    children_mut(st, to_parent)?.insert(to_name.clone(), node);
                    notes.push((to_parent.to_vec(), to_name.clone(), ChangeKind::Created));
                    Ok(entry)
                })
            });
        ready(r)
    }

    fn watch(&self, dir: &Url, sink: ChangeSink) -> VfsResult<WatchGuard> {
        let p = self.path(dir)?;
        let id = self.counter.fetch_add(1, Ordering::Relaxed);
        self.with(&[&p], |st, _| {
            if !matches!(lookup(st, &p)?.kind, Kind::Dir(_)) {
                return Err(VfsError::NotADirectory(display(&p)));
            }
            st.watchers
                .entry(p.clone())
                .or_default()
                .push(Watcher { id, sink });
            Ok(())
        })?;
        Ok(Box::new(WatchRegistration {
            state: Arc::downgrade(&self.state),
            dir: p,
            id,
        }))
    }

    fn disk_usage<'a>(&'a self, _uri: &'a Url) -> BoxFuture<'a, VfsResult<DiskUsage>> {
        fn used(n: &Node) -> u64 {
            match &n.kind {
                Kind::File(d) => d.len() as u64,
                Kind::Dir(c) => c.values().map(used).sum(),
                Kind::Symlink(_) => 0,
            }
        }
        let st = self.state.lock();
        let used = used(&st.root) + st.trash.values().map(|t| used(&t.node)).sum::<u64>();
        ready(Ok(DiskUsage {
            total: CAPACITY,
            available: CAPACITY.saturating_sub(used),
        }))
    }
}
