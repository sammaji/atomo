//! An in-memory, writable file-system provider for the runtime host's
//! tests: it runs the VFS conformance kit through the `vfs-provider` world.
//! Rebuild the committed fixture with `scripts/build-wasm-plugins.sh`
//! (→ `tests/fixtures/mem-provider/backend/mem_provider.wasm`).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use atomo_plugin::provider::{
    uri, Entries, EntriesImpl, Entry, FsError, Provider, ProviderCaps, WriteMode, Writer,
    WriterImpl,
};

enum Kind {
    Dir(BTreeMap<String, Node>),
    File(Vec<u8>),
}

struct Node {
    kind: Kind,
    version: u64,
}

thread_local! {
    static ROOT: RefCell<Node> = const {
        RefCell::new(Node {
            kind: Kind::Dir(BTreeMap::new()),
            version: 1,
        })
    };
    static VERSIONS: Cell<u64> = const { Cell::new(1) };
}

fn next_version() -> u64 {
    VERSIONS.with(|v| {
        v.set(v.get() + 1);
        v.get()
    })
}

fn path(target: &str) -> Result<Vec<String>, FsError> {
    uri::path_segments(target).map_err(|e| FsError::Io(e.to_string()))
}

fn entry(name: &str, node: &Node) -> Entry {
    let mut e = match &node.kind {
        Kind::Dir(_) => Entry::dir(name),
        Kind::File(data) => Entry::file(name, data.len() as u64),
    };
    e.version = Some(node.version.to_string());
    e
}

fn lookup<'a>(mut node: &'a Node, path: &[String]) -> Result<&'a Node, FsError> {
    for seg in path {
        node = match &node.kind {
            Kind::Dir(children) => children.get(seg).ok_or(FsError::NotFound)?,
            Kind::File(_) => return Err(FsError::NotADirectory),
        };
    }
    Ok(node)
}

fn dir_mut<'a>(
    mut node: &'a mut Node,
    path: &[String],
) -> Result<&'a mut BTreeMap<String, Node>, FsError> {
    for seg in path {
        node = match &mut node.kind {
            Kind::Dir(children) => children.get_mut(seg).ok_or(FsError::NotFound)?,
            Kind::File(_) => return Err(FsError::NotADirectory),
        };
    }
    match &mut node.kind {
        Kind::Dir(children) => Ok(children),
        Kind::File(_) => Err(FsError::NotADirectory),
    }
}

fn with_root<R>(f: impl FnOnce(&mut Node) -> R) -> R {
    ROOT.with(|r| f(&mut r.borrow_mut()))
}

/// `(parent path, name)`; the root has no parent and cannot be replaced.
fn split(path: &[String]) -> Result<(&[String], &String), FsError> {
    path.split_last()
        .map(|(name, parent)| (parent, name))
        .ok_or(FsError::PermissionDenied)
}

pub struct Mem;

pub struct Listing(RefCell<std::vec::IntoIter<Entry>>);

impl EntriesImpl for Listing {
    fn next(&self, max: u32) -> Result<Vec<Entry>, FsError> {
        Ok(self.0.borrow_mut().by_ref().take(max as usize).collect())
    }
}

pub struct Upload {
    path: Vec<String>,
    mode: WriteMode,
    data: RefCell<Vec<u8>>,
    done: Cell<bool>,
}

/// Create-new fails on an existing target; nothing replaces a directory.
fn check_target(
    children: &BTreeMap<String, Node>,
    name: &str,
    mode: WriteMode,
) -> Result<(), FsError> {
    match children.get(name) {
        Some(Node {
            kind: Kind::Dir(_), ..
        }) => Err(FsError::IsADirectory),
        Some(_) if mode == WriteMode::CreateNew => Err(FsError::AlreadyExists),
        _ => Ok(()),
    }
}

impl WriterImpl for Upload {
    fn write(&self, data: Vec<u8>) -> Result<(), FsError> {
        if self.done.get() {
            return Err(FsError::Io("the write ended".into()));
        }
        self.data.borrow_mut().extend_from_slice(&data);
        Ok(())
    }

    fn commit(&self) -> Result<Entry, FsError> {
        if self.done.replace(true) {
            return Err(FsError::Io("the write ended".into()));
        }
        let (parent, name) = split(&self.path)?;
        with_root(|root| {
            let children = dir_mut(root, parent)?;
            check_target(children, name, self.mode)?;
            let node = Node {
                kind: Kind::File(self.data.take()),
                version: next_version(),
            };
            let e = entry(name, &node);
            children.insert(name.clone(), node);
            Ok(e)
        })
    }

    fn abort(&self) {
        self.done.set(true);
        self.data.take();
    }
}

impl Provider for Mem {
    type Entries = Listing;
    type Writer = Upload;

    fn capabilities() -> ProviderCaps {
        ProviderCaps::WRITE | ProviderCaps::RENAME | ProviderCaps::RANDOM_ACCESS
    }

    fn stat(target: String) -> Result<Entry, FsError> {
        let path = path(&target)?;
        // Lets the tests crash the instance on purpose.
        if path.last().is_some_and(|n| n == "__panic") {
            panic!("asked to panic");
        }
        with_root(|root| {
            let node = lookup(root, &path)?;
            Ok(entry(path.last().map_or("", |s| s.as_str()), node))
        })
    }

    fn list(dir: String) -> Result<Entries, FsError> {
        let path = path(&dir)?;
        let entries: Vec<Entry> = with_root(|root| match &lookup(root, &path)?.kind {
            Kind::Dir(children) => Ok(children.iter().map(|(n, c)| entry(n, c)).collect()),
            Kind::File(_) => Err(FsError::NotADirectory),
        })?;
        Ok(Entries::new(Listing(RefCell::new(entries.into_iter()))))
    }

    fn read(target: String, offset: u64, len: u32) -> Result<Vec<u8>, FsError> {
        let path = path(&target)?;
        with_root(|root| match &lookup(root, &path)?.kind {
            Kind::File(data) => {
                let start = (offset as usize).min(data.len());
                let end = start.saturating_add(len as usize).min(data.len());
                Ok(data[start..end].to_vec())
            }
            Kind::Dir(_) => Err(FsError::IsADirectory),
        })
    }

    fn write(target: String, mode: WriteMode) -> Result<Writer, FsError> {
        let path = path(&target)?;
        let (parent, name) = split(&path)?;
        with_root(|root| check_target(dir_mut(root, parent)?, name, mode))?;
        Ok(Writer::new(Upload {
            path,
            mode,
            data: RefCell::new(Vec::new()),
            done: Cell::new(false),
        }))
    }

    fn create_dir(target: String) -> Result<Entry, FsError> {
        let path = path(&target)?;
        let (parent, name) = split(&path).map_err(|_| FsError::AlreadyExists)?;
        with_root(|root| {
            let children = dir_mut(root, parent)?;
            if children.contains_key(name) {
                return Err(FsError::AlreadyExists);
            }
            let node = Node {
                kind: Kind::Dir(BTreeMap::new()),
                version: next_version(),
            };
            let e = entry(name, &node);
            children.insert(name.clone(), node);
            Ok(e)
        })
    }

    fn rename(source: String, target: String, overwrite: bool) -> Result<Entry, FsError> {
        let (from, to) = (path(&source)?, path(&target)?);
        let (from_parent, from_name) = split(&from)?;
        let (to_parent, to_name) = split(&to)?;
        if to.len() > from.len() && to.starts_with(&from) {
            return Err(FsError::Io("cannot move a directory into itself".into()));
        }
        with_root(|root| {
            lookup(root, &from)?;
            let target_dir = dir_mut(root, to_parent)?;
            if from == to {
                return Ok(entry(to_name, &target_dir[to_name]));
            }
            match target_dir.get(to_name) {
                Some(_) if !overwrite => return Err(FsError::AlreadyExists),
                Some(Node {
                    kind: Kind::Dir(_), ..
                }) => return Err(FsError::IsADirectory),
                _ => {}
            }
            let node = dir_mut(root, from_parent)?
                .remove(from_name)
                .ok_or(FsError::NotFound)?;
            let e = entry(to_name, &node);
            dir_mut(root, to_parent)?.insert(to_name.clone(), node);
            Ok(e)
        })
    }

    fn delete(target: String, recursive: bool) -> Result<(), FsError> {
        let path = path(&target)?;
        let (parent, name) = split(&path)?;
        with_root(|root| {
            let children = dir_mut(root, parent)?;
            match children.get(name) {
                None => return Err(FsError::NotFound),
                Some(Node {
                    kind: Kind::Dir(c), ..
                }) if !c.is_empty() && !recursive => return Err(FsError::NotEmpty),
                Some(_) => {}
            }
            children.remove(name);
            Ok(())
        })
    }
}

#[cfg(target_arch = "wasm32")]
atomo_plugin::provider::export!(Mem);
