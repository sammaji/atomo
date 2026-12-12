//! The file system: `gdrive://` paths resolved to Drive IDs through cached
//! folder listings.
//!
//! ```text
//! gdrive:///                               My Drive, Shared with me, Shared drives
//! gdrive:///My%20Drive/Projects/plan.pdf   a path under the user's root folder
//! gdrive:///Shared%20with%20me/…           items others shared with the user
//! gdrive:///Shared%20drives/Team/…         a shared drive by name
//! ```
//!
//! Every path segment is a display name (see [`crate::names`]); a folder's
//! names are computed from its whole listing, which is cached per folder
//! for [`Drive::ttl`]. `list` always fetches afresh; `stat` and `read` use
//! the cache and refetch a folder once when a name is missing from it.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use atomo_plugin::provider::{Entry, FsError};

use crate::api::{DriveApi, Query, Transport};
use crate::model::{created_key, virtual_dir, Content, Corpus, ExportStyle, Node, NodeKind};
use crate::names::{disambiguate, sanitize, Candidate};

pub const MY_DRIVE: &str = "My Drive";
pub const SHARED_WITH_ME: &str = "Shared with me";
pub const SHARED_DRIVES: &str = "Shared drives";

/// How long a folder listing answers `stat` and `read` without a refetch.
pub const DEFAULT_TTL: Duration = Duration::from_secs(30);
/// Exports kept for ranged reads (each is up to 10 MB).
const EXPORT_CACHE: usize = 4;

/// A directory of the tree.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Dir {
    Root,
    SharedWithMe,
    SharedDrives,
    Folder { id: String, corpus: Corpus },
}

impl Dir {
    fn my_drive() -> Dir {
        Dir::Folder {
            id: "root".into(),
            corpus: Corpus::User,
        }
    }
}

/// What a path names.
#[derive(Debug, Clone)]
pub enum Target {
    Dir { dir: Dir, entry: Entry },
    File(Node),
}

/// A folder's children with their display names.
struct Listing {
    nodes: Vec<Node>,
    fetched: Instant,
}

impl Listing {
    fn find(&self, name: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.name == name)
    }
}

/// A finished export, for reads at any offset.
struct Export {
    id: String,
    version: Option<String>,
    bytes: Vec<u8>,
}

pub struct Drive<T> {
    api: DriveApi<T>,
    style: ExportStyle,
    ttl: Duration,
    listings: HashMap<Dir, Listing>,
    exports: VecDeque<Export>,
}

impl<T: Transport> Drive<T> {
    pub fn new(api: DriveApi<T>, style: ExportStyle) -> Drive<T> {
        Drive {
            api,
            style,
            ttl: DEFAULT_TTL,
            listings: HashMap::new(),
            exports: VecDeque::new(),
        }
    }

    pub fn with_ttl(mut self, ttl: Duration) -> Drive<T> {
        self.ttl = ttl;
        self
    }

    pub fn stat(&mut self, path: &[String]) -> Result<Entry, FsError> {
        match self.resolve(path)? {
            Target::Dir { entry, .. } => Ok(entry),
            Target::File(node) => {
                let node = self.complete(node)?;
                Ok(node.entry())
            }
        }
    }

    pub fn list(&mut self, path: &[String]) -> Result<Vec<Entry>, FsError> {
        let dir = match self.resolve(path)? {
            Target::Dir { dir, .. } => dir,
            Target::File(_) => return Err(FsError::NotADirectory),
        };
        if dir == Dir::Root {
            return Ok([MY_DRIVE, SHARED_WITH_ME, SHARED_DRIVES]
                .into_iter()
                .map(virtual_dir)
                .collect());
        }
        let listing = self.fetch(&dir)?;
        Ok(listing.nodes.iter().map(|n| n.entry()).collect())
    }

    pub fn read(&mut self, path: &[String], offset: u64, len: u32) -> Result<Vec<u8>, FsError> {
        let node = match self.resolve(path)? {
            Target::Dir { .. } => return Err(FsError::IsADirectory),
            Target::File(node) => node,
        };
        match &node.kind {
            NodeKind::File(Content::Blob { size: Some(size) }) if offset >= *size => Ok(Vec::new()),
            NodeKind::File(Content::Blob { .. }) => self.api.download(&node.id, offset, len),
            NodeKind::File(Content::Export(_)) => {
                let bytes = self.exported(&node)?;
                let start = (offset as usize).min(bytes.len());
                let end = start.saturating_add(len as usize).min(bytes.len());
                Ok(bytes[start..end].to_vec())
            }
            NodeKind::Folder(_) => Err(FsError::IsADirectory),
        }
    }

    /// Resolve `path` from the top: each segment is looked up in its
    /// parent's listing.
    pub fn resolve(&mut self, path: &[String]) -> Result<Target, FsError> {
        let Some((top, rest)) = path.split_first() else {
            return Ok(Target::Dir {
                dir: Dir::Root,
                entry: virtual_dir(""),
            });
        };
        let start = match top.as_str() {
            MY_DRIVE => Dir::my_drive(),
            SHARED_WITH_ME => Dir::SharedWithMe,
            SHARED_DRIVES => Dir::SharedDrives,
            _ => return Err(FsError::NotFound),
        };
        let mut target = Target::Dir {
            dir: start,
            entry: virtual_dir(top),
        };
        for segment in rest {
            let dir = match target {
                Target::Dir { dir, .. } => dir,
                Target::File(_) => return Err(FsError::NotADirectory),
            };
            let node = self.child(&dir, segment)?;
            target = match &node.kind {
                NodeKind::Folder(corpus) => Target::Dir {
                    dir: Dir::Folder {
                        id: node.id.clone(),
                        corpus: corpus.clone(),
                    },
                    entry: node.entry(),
                },
                NodeKind::File(_) => Target::File(node),
            };
        }
        Ok(target)
    }

    /// The child `name` of `dir`, from the cache when fresh; a miss
    /// refetches once (the item may be new).
    fn child(&mut self, dir: &Dir, name: &str) -> Result<Node, FsError> {
        let fresh = self
            .listings
            .get(dir)
            .is_some_and(|l| l.fetched.elapsed() < self.ttl);
        if fresh {
            if let Some(node) = self.listings[dir].find(name) {
                return Ok(node.clone());
            }
        }
        self.fetch(dir)?
            .find(name)
            .cloned()
            .ok_or(FsError::NotFound)
    }

    /// Fetch `dir`'s listing and cache it.
    fn fetch(&mut self, dir: &Dir) -> Result<&Listing, FsError> {
        let nodes = match dir {
            Dir::Root => Vec::new(),
            Dir::SharedDrives => self.drive_nodes()?,
            Dir::SharedWithMe => self.file_nodes(&Query::SharedWithMe)?,
            Dir::Folder { id, corpus } => self.file_nodes(&Query::Children {
                folder: id.clone(),
                corpus: corpus.clone(),
            })?,
        };
        let listing = Listing {
            nodes: named(nodes),
            fetched: Instant::now(),
        };
        self.listings.insert(dir.clone(), listing);
        Ok(&self.listings[dir])
    }

    fn file_nodes(&self, query: &Query) -> Result<Vec<Node>, FsError> {
        Ok(self
            .api
            .list_files(query)?
            .iter()
            .filter_map(|f| Node::from_file(f, self.style))
            .collect())
    }

    /// Shared drives as folders: a drive's root folder has the drive's ID.
    fn drive_nodes(&self) -> Result<Vec<Node>, FsError> {
        Ok(self
            .api
            .shared_drives()?
            .into_iter()
            .map(|d| Node {
                kind: NodeKind::Folder(Corpus::Drive(d.id.clone())),
                id: d.id,
                name: d.name,
                mime: None,
                created: d.created_time,
                modified: None,
                version: None,
                shortcut: None,
            })
            .collect())
    }

    /// A shortcut to a file is listed without its target's size and
    /// version: fetch them.
    fn complete(&self, node: Node) -> Result<Node, FsError> {
        if node.shortcut.is_none() || node.kind != (NodeKind::File(Content::Blob { size: None })) {
            return Ok(node);
        }
        let target = self.api.file(&node.id)?;
        let resolved = Node::from_file(&target, self.style).ok_or(FsError::Unsupported)?;
        Ok(Node {
            name: node.name,
            shortcut: node.shortcut,
            ..resolved
        })
    }

    /// A document's export, from the cache or fetched on its first read.
    fn exported(&mut self, node: &Node) -> Result<&[u8], FsError> {
        let NodeKind::File(Content::Export(format)) = &node.kind else {
            return Err(FsError::Io("not an exported document".into()));
        };
        let cached = |e: &Export| e.id == node.id && e.version == node.version;
        if !self.exports.iter().any(cached) {
            let bytes = self.api.export(&node.id, format.mime)?;
            self.exports.retain(|e| e.id != node.id);
            if self.exports.len() == EXPORT_CACHE {
                self.exports.pop_front();
            }
            self.exports.push_back(Export {
                id: node.id.clone(),
                version: node.version.clone(),
                bytes,
            });
        }
        let export = self.exports.iter().find(|e| cached(e)).expect("cached");
        Ok(&export.bytes)
    }
}

/// Valid, unique display names, in a stable order (by name).
fn named(mut nodes: Vec<Node>) -> Vec<Node> {
    for node in &mut nodes {
        node.name = sanitize(&node.name);
    }
    let names = {
        let candidates: Vec<Candidate<'_>> = nodes
            .iter()
            .map(|n| Candidate {
                name: &n.name,
                id: &n.id,
                created: created_key(n),
                is_folder: n.is_folder(),
            })
            .collect();
        disambiguate(&candidates)
    };
    for (node, name) in nodes.iter_mut().zip(names) {
        node.name = name;
    }
    nodes.sort_by(|a, b| a.name.cmp(&b.name));
    nodes
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::api::fake::{response, Fake};
    use crate::model::FOLDER_MIME;

    fn file(id: &str, name: &str, mime: &str) -> Value {
        json!({
            "id": id, "name": name, "mimeType": mime, "size": "11",
            "createdTime": "2024-01-01T00:00:00Z", "modifiedTime": "2024-01-02T00:00:00Z",
            "md5Checksum": format!("md5-{id}"), "version": "3"
        })
    }

    fn children(parent: &str) -> String {
        format!("q=%27{parent}%27%20in%20parents")
    }

    fn drive(fake: &Fake) -> Drive<Fake> {
        Drive::new(
            DriveApi::new(fake.clone(), "https://drive.test"),
            ExportStyle::Office,
        )
    }

    fn path(p: &str) -> Vec<String> {
        p.split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// My Drive: `Projects/` (with `plan.txt` twice), `a/b`, and a doc.
    fn tree() -> Fake {
        let fake = Fake::default();
        let mut older = file("P1", "plan.txt", "text/plain");
        older["createdTime"] = json!("2023-01-01T00:00:00Z");
        fake.json(
            &children("root"),
            json!({ "files": [
                file("D1", "Projects", FOLDER_MIME),
                file("G1", "Budget", "application/vnd.google-apps.spreadsheet"),
                file("A1", "a/b", "text/plain"),
            ]}),
        )
        .json(
            &children("D1"),
            json!({ "files": [file("P2", "plan.txt", "text/plain"), older] }),
        );
        fake
    }

    #[test]
    fn resolves_paths_to_ids() {
        let fake = tree();
        let mut d = drive(&fake);
        let names: Vec<String> = d
            .list(&path("My Drive"))
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["Budget.xlsx", "Projects", "a\u{2215}b"]);

        let entry = d.stat(&path("My Drive/Projects/plan.txt")).unwrap();
        assert_eq!(entry.extra[0], ("gdrive.id".to_owned(), "P1".to_owned()));
        let entry = d.stat(&path("My Drive/Projects/plan ~P2.txt")).unwrap();
        assert_eq!(entry.extra[0].1, "P2");
        let Target::File(node) = d.resolve(&path("My Drive/a\u{2215}b")).unwrap() else {
            panic!("a file")
        };
        assert_eq!(node.id, "A1");

        // Root and Shared drives stats come without a request.
        let before = fake.urls().len();
        assert!(d.stat(&[]).unwrap().name.is_empty());
        assert_eq!(
            d.stat(&path("Shared drives")).unwrap().name,
            "Shared drives"
        );
        assert_eq!(fake.urls().len(), before);

        assert!(matches!(d.stat(&path("Elsewhere")), Err(FsError::NotFound)));
        assert!(matches!(
            d.stat(&path("My Drive/nope")),
            Err(FsError::NotFound)
        ));
        assert!(matches!(
            d.list(&path("My Drive/a\u{2215}b")),
            Err(FsError::NotADirectory)
        ));
        assert!(matches!(
            d.stat(&path("My Drive/a\u{2215}b/x")),
            Err(FsError::NotADirectory)
        ));
        assert!(matches!(
            d.read(&path("My Drive/Projects"), 0, 1),
            Err(FsError::IsADirectory)
        ));
    }

    #[test]
    fn caches_listings_and_refetches_on_a_miss() {
        let fake = tree();
        let mut d = drive(&fake);
        d.stat(&path("My Drive/Projects/plan.txt")).unwrap();
        d.stat(&path("My Drive/Projects/plan ~P2.txt")).unwrap();
        assert_eq!(fake.count(&children("root")), 1);
        assert_eq!(fake.count(&children("D1")), 1);
        // A name not in the cache: fetched once more, then not found.
        assert!(d.stat(&path("My Drive/Projects/new.txt")).is_err());
        assert_eq!(fake.count(&children("D1")), 2);
        // `list` always fetches.
        d.list(&path("My Drive/Projects")).unwrap();
        assert_eq!(fake.count(&children("D1")), 3);
        // An expired cache is refetched.
        let mut d = drive(&fake).with_ttl(Duration::ZERO);
        d.stat(&path("My Drive/Projects")).unwrap();
        d.stat(&path("My Drive/Projects")).unwrap();
        assert_eq!(fake.count(&children("root")), 3);
    }

    #[test]
    fn shared_drives_and_shared_with_me() {
        let fake = Fake::default();
        fake.json(
            "/drive/v3/drives?",
            json!({ "drives": [
                { "id": "0AT", "name": "Team", "createdTime": "2020-01-01T00:00:00Z" },
                { "id": "0AU", "name": "Team", "createdTime": "2021-01-01T00:00:00Z" }
            ]}),
        )
        .json(
            &children("0AU"),
            json!({ "files": [file("R1", "r.md", "text/markdown")] }),
        )
        .json(
            "sharedWithMe",
            json!({ "files": [file("S1", "s.png", "image/png")] }),
        );
        let mut d = drive(&fake);
        let names: Vec<String> = d
            .list(&path("Shared drives"))
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["Team", "Team ~0AU"]);
        let names: Vec<String> = d
            .list(&path("Shared drives/Team ~0AU"))
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["r.md"]);
        assert!(fake
            .urls()
            .last()
            .unwrap()
            .contains("corpora=drive&driveId=0AU"));
        assert_eq!(
            d.stat(&path("Shared with me/s.png")).unwrap().size,
            Some(11)
        );
        let root: Vec<String> = d.list(&[]).unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(root, [MY_DRIVE, SHARED_WITH_ME, SHARED_DRIVES]);
    }

    #[test]
    fn reads_blobs_and_exports() {
        let fake = tree();
        fake.on("/files/P1?alt=media", vec![response(206, "hello")])
            .on(
                "/files/G1/export?mimeType=application%2Fvnd.openxmlformats",
                vec![response(200, "0123456789")],
            );
        let mut d = drive(&fake);
        assert_eq!(
            d.read(&path("My Drive/Projects/plan.txt"), 0, 5).unwrap(),
            b"hello"
        );
        // Past the known size: no request.
        let before = fake.urls().len();
        assert!(d
            .read(&path("My Drive/Projects/plan.txt"), 11, 5)
            .unwrap()
            .is_empty());
        assert_eq!(fake.urls().len(), before);

        // Drive knows no size for documents: none is reported, and nothing
        // is exported until the first read.
        let listed = d.list(&path("My Drive")).unwrap();
        assert_eq!(
            listed
                .iter()
                .find(|e| e.name == "Budget.xlsx")
                .unwrap()
                .size,
            None
        );
        assert_eq!(d.stat(&path("My Drive/Budget.xlsx")).unwrap().size, None);
        assert_eq!(fake.count("/export?"), 0);
        assert_eq!(d.read(&path("My Drive/Budget.xlsx"), 2, 3).unwrap(), b"234");
        assert_eq!(d.read(&path("My Drive/Budget.xlsx"), 8, 5).unwrap(), b"89");
        assert!(d
            .read(&path("My Drive/Budget.xlsx"), 10, 5)
            .unwrap()
            .is_empty());
        assert_eq!(fake.count("/export?"), 1, "one export serves every range");
    }

    #[test]
    fn file_shortcuts_take_their_targets_metadata() {
        let fake = Fake::default();
        fake.json(
            &children("root"),
            json!({ "files": [{
                "id": "S1", "name": "Link", "mimeType": "application/vnd.google-apps.shortcut",
                "shortcutDetails": { "targetId": "T1", "targetMimeType": "image/png" }
            }]}),
        )
        .json("/files/T1?fields", file("T1", "photo.png", "image/png"));
        let mut d = drive(&fake);
        let entry = d.stat(&path("My Drive/Link")).unwrap();
        assert_eq!(entry.name, "Link");
        assert_eq!(entry.size, Some(11));
        assert_eq!(entry.version.as_deref(), Some("md5-T1"));
    }
}
