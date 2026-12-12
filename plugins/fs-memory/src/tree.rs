//! The in-memory tree and the lock-holding helpers every operation shares.

use std::collections::{BTreeMap, HashMap};
use std::ops::Bound;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use atomo_vfs::{ChangeKind, ChangeSink, Entry, EntryKind, Url, VfsError, VfsResult, WriteMode};
use percent_encoding::percent_decode_str;

use crate::MemFs;

#[derive(Clone)]
pub(crate) enum Kind {
    File(Arc<Vec<u8>>),
    Dir(BTreeMap<String, Node>),
    Symlink(String),
}

#[derive(Clone)]
pub(crate) struct Node {
    pub(crate) kind: Kind,
    pub(crate) created_ms: i64,
    pub(crate) modified_ms: i64,
    pub(crate) version: u64,
    pub(crate) readonly: bool,
    /// Report the size as unknown (like a provider that exports on read).
    pub(crate) size_unknown: bool,
}

pub(crate) struct Trashed {
    pub(crate) path: Vec<String>,
    pub(crate) node: Node,
}

pub(crate) struct Watcher {
    pub(crate) id: u64,
    pub(crate) sink: ChangeSink,
}

pub(crate) struct State {
    pub(crate) root: Node,
    pub(crate) trash: HashMap<u64, Trashed>,
    pub(crate) watchers: HashMap<Vec<String>, Vec<Watcher>>,
    /// Injected failures: the next operation touching the path fails once.
    pub(crate) faults: Vec<(Vec<String>, VfsError)>,
}

impl State {
    pub(crate) fn new(root: Node) -> Self {
        State {
            root,
            trash: HashMap::new(),
            watchers: HashMap::new(),
            faults: Vec::new(),
        }
    }
}

/// A change to report after the lock is released.
pub(crate) type Note = (Vec<String>, String, ChangeKind);

impl Node {
    pub(crate) fn new(kind: Kind, version: u64) -> Self {
        let now = now_ms();
        Node {
            kind,
            created_ms: now,
            modified_ms: now,
            version,
            readonly: false,
            size_unknown: false,
        }
    }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub(crate) fn display(path: &[String]) -> String {
    format!("/{}", path.join("/"))
}

/// `/a/b` (or a `mem:` URI path) → `["a", "b"]`, percent-decoded.
pub(crate) fn split(path: &str) -> Vec<String> {
    path.split('/')
        .filter(|s| !s.is_empty())
        .map(|s| percent_decode_str(s).decode_utf8_lossy().into_owned())
        .collect()
}

impl MemFs {
    pub(crate) fn seed(&self, path: &str, node: Node) -> Url {
        let p = split(path);
        let (name, parent) = p.split_last().expect("not the root");
        let notes = {
            let mut st = self.state.lock();
            let mut notes = Vec::new();
            self.mkdirs(&mut st, parent, &mut notes);
            let dir = children_mut(&mut st, parent).expect("parents were created");
            let kind = if dir.contains_key(name) {
                ChangeKind::Modified
            } else {
                ChangeKind::Created
            };
            dir.insert(name.clone(), node);
            notes.push((parent.to_vec(), name.clone(), kind));
            notes
        };
        self.notify(notes);
        self.uri(path)
    }

    pub(crate) fn mkdirs(&self, st: &mut State, path: &[String], notes: &mut Vec<Note>) {
        for i in 0..path.len() {
            let dir = children_mut(st, &path[..i]).expect("a seeded parent is a directory");
            if !dir.contains_key(&path[i]) {
                dir.insert(path[i].clone(), self.node(Kind::Dir(BTreeMap::new())));
                notes.push((path[..i].to_vec(), path[i].clone(), ChangeKind::Created));
            }
        }
    }

    pub(crate) fn node(&self, kind: Kind) -> Node {
        Node::new(kind, self.counter.fetch_add(1, Ordering::Relaxed))
    }

    pub(crate) fn path(&self, uri: &Url) -> VfsResult<Vec<String>> {
        if uri.scheme() != self.scheme {
            return Err(VfsError::InvalidUri(format!(
                "{uri} is not a {} URI",
                self.scheme
            )));
        }
        Ok(split(uri.path()))
    }

    pub(crate) fn notify(&self, notes: Vec<Note>) {
        if notes.is_empty() {
            return;
        }
        let sinks: Vec<(ChangeSink, String, ChangeKind)> = {
            let st = self.state.lock();
            notes
                .into_iter()
                .flat_map(|(dir, name, kind)| {
                    st.watchers
                        .get(&dir)
                        .into_iter()
                        .flatten()
                        .map(move |w| (w.sink.clone(), name.clone(), kind))
                })
                .collect()
        };
        for (sink, name, kind) in sinks {
            sink.changed(&name, kind);
        }
    }

    /// Run `f` under the lock after consuming any injected fault for `paths`.
    pub(crate) fn with<T>(
        &self,
        paths: &[&[String]],
        f: impl FnOnce(&mut State, &mut Vec<Note>) -> VfsResult<T>,
    ) -> VfsResult<T> {
        let mut notes = Vec::new();
        let result = {
            let mut st = self.state.lock();
            if let Some(i) = st
                .faults
                .iter()
                .position(|(p, _)| paths.contains(&p.as_slice()))
            {
                return Err(st.faults.remove(i).1);
            }
            f(&mut st, &mut notes)
        };
        self.notify(notes);
        result
    }

    pub(crate) fn entry(name: &str, n: &Node) -> Entry {
        let (kind, size) = match &n.kind {
            Kind::File(d) => (EntryKind::File, d.len() as u64),
            Kind::Dir(_) => (EntryKind::Directory, 0),
            Kind::Symlink(t) => (EntryKind::Symlink, t.len() as u64),
        };
        Entry {
            name: name.into(),
            kind,
            size: if n.size_unknown { 0 } else { size },
            size_unknown: n.size_unknown,
            modified_ms: n.modified_ms,
            created_ms: n.created_ms,
            version: n.version,
            hidden: name.starts_with('.'),
            readonly: n.readonly,
            ..Default::default()
        }
    }

    pub(crate) fn entry_at(st: &State, path: &[String]) -> VfsResult<Entry> {
        let n = lookup(st, path)?;
        Ok(Self::entry(path.last().map_or("", |s| s.as_str()), n))
    }

    pub(crate) fn fresh(&self, mut n: Node) -> Node {
        n.version = self.counter.fetch_add(1, Ordering::Relaxed);
        n.modified_ms = now_ms();
        n
    }

    pub(crate) fn list_page(
        &self,
        path: &[String],
        after: Option<&str>,
        size: usize,
    ) -> VfsResult<(Vec<Entry>, bool)> {
        let st = self.state.lock();
        let Kind::Dir(children) = &lookup(&st, path)?.kind else {
            return Err(VfsError::NotADirectory(display(path)));
        };
        let range = match after {
            Some(a) => children.range::<str, _>((Bound::Excluded(a), Bound::Unbounded)),
            None => children.range::<str, _>(..),
        };
        let mut it = range.peekable();
        let page: Vec<Entry> = it
            .by_ref()
            .take(size)
            .map(|(k, n)| Self::entry(k, n))
            .collect();
        Ok((page, it.peek().is_none()))
    }

    pub(crate) fn write_file(
        &self,
        path: &[String],
        data: Vec<u8>,
        mode: WriteMode,
    ) -> VfsResult<Entry> {
        self.with(&[path], |st, notes| {
            let (name, parent) = split_last(path)?;
            check_parent_writable(st, parent)?;
            let dir = children_mut(st, parent)?;
            let created_ms = match dir.get(name) {
                Some(_) if mode == WriteMode::CreateNew => {
                    return Err(VfsError::AlreadyExists(display(path)))
                }
                Some(Node {
                    kind: Kind::Dir(_), ..
                }) => return Err(VfsError::IsADirectory(display(path))),
                Some(n) if n.readonly => return Err(VfsError::PermissionDenied(display(path))),
                Some(n) => Some(n.created_ms),
                None => None,
            };
            let mut node = self.node(Kind::File(Arc::new(data)));
            node.created_ms = created_ms.unwrap_or(node.created_ms);
            let kind = if created_ms.is_some() {
                ChangeKind::Modified
            } else {
                ChangeKind::Created
            };
            let entry = Self::entry(name, &node);
            dir.insert(name.clone(), node);
            notes.push((parent.to_vec(), name.clone(), kind));
            Ok(entry)
        })
    }
}

pub(crate) fn split_last(path: &[String]) -> VfsResult<(&String, &[String])> {
    path.split_last()
        .ok_or_else(|| VfsError::PermissionDenied("the root cannot be modified".into()))
}

pub(crate) fn lookup<'a>(st: &'a State, path: &[String]) -> VfsResult<&'a Node> {
    let mut node = &st.root;
    for (i, seg) in path.iter().enumerate() {
        node = match &node.kind {
            Kind::Dir(c) => c
                .get(seg)
                .ok_or_else(|| VfsError::NotFound(display(&path[..=i])))?,
            _ => return Err(VfsError::NotADirectory(display(&path[..i]))),
        };
    }
    Ok(node)
}

pub(crate) fn lookup_mut<'a>(st: &'a mut State, path: &[String]) -> VfsResult<&'a mut Node> {
    let mut node = &mut st.root;
    for (i, seg) in path.iter().enumerate() {
        node = match &mut node.kind {
            Kind::Dir(c) => c
                .get_mut(seg)
                .ok_or_else(|| VfsError::NotFound(display(&path[..=i])))?,
            _ => return Err(VfsError::NotADirectory(display(&path[..i]))),
        };
    }
    Ok(node)
}

pub(crate) fn children_mut<'a>(
    st: &'a mut State,
    dir: &[String],
) -> VfsResult<&'a mut BTreeMap<String, Node>> {
    match &mut lookup_mut(st, dir)?.kind {
        Kind::Dir(c) => Ok(c),
        _ => Err(VfsError::NotADirectory(display(dir))),
    }
}

pub(crate) fn check_parent_writable(st: &State, parent: &[String]) -> VfsResult<()> {
    let n = lookup(st, parent)?;
    match n.kind {
        Kind::Dir(_) if n.readonly => Err(VfsError::PermissionDenied(display(parent))),
        Kind::Dir(_) => Ok(()),
        _ => Err(VfsError::NotADirectory(display(parent))),
    }
}

pub(crate) fn check_tree_writable(n: &Node, path: &[String]) -> VfsResult<()> {
    if n.readonly {
        return Err(VfsError::PermissionDenied(display(path)));
    }
    Ok(())
}
