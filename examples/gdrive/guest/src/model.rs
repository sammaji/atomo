//! Drive's file resources and what each becomes in the file system.
//!
//! - Folders are directories; files with content are files read with
//!   `alt=media`.
//! - Google Docs, Sheets, Slides and Drawings have no content of their own:
//!   they appear as exported files (`Budget` → `Budget.xlsx`, or `.pdf`)
//!   with no size: they are exported on their first read.
//! - Shortcuts stand for their target (a shortcut to a folder browses it).
//! - Other Google types (Forms, Sites, Maps…) cannot be downloaded and are
//!   left out.

use atomo_plugin::provider::{Entry, EntryFlags, EntryKind};
use serde::Deserialize;

use crate::time::parse_rfc3339;

pub const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
pub const SHORTCUT_MIME: &str = "application/vnd.google-apps.shortcut";

/// The fields asked for on every file resource.
pub const FILE_FIELDS: &str = "id,name,mimeType,size,createdTime,modifiedTime,md5Checksum,\
version,driveId,shortcutDetails(targetId,targetMimeType)";

/// A file resource, as listed or fetched (only the fields asked for).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveFile {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    /// int64 values arrive as JSON strings.
    #[serde(default)]
    pub size: Option<String>,
    #[serde(default)]
    pub created_time: Option<String>,
    #[serde(default)]
    pub modified_time: Option<String>,
    #[serde(default)]
    pub md5_checksum: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    /// Set for items of a shared drive.
    #[serde(default)]
    pub drive_id: Option<String>,
    #[serde(default)]
    pub shortcut_details: Option<ShortcutDetails>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutDetails {
    pub target_id: String,
    pub target_mime_type: String,
}

/// A shared drive, as listed.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedDrive {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub created_time: Option<String>,
}

/// How Google Workspace documents are exported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportStyle {
    /// `.docx`, `.xlsx`, `.pptx`: editable elsewhere.
    #[default]
    Office,
    /// `.pdf` for everything: faithful and previewable.
    Pdf,
}

impl ExportStyle {
    /// The setting's value (`"office"` or `"pdf"`).
    pub fn parse(value: &str) -> ExportStyle {
        match value {
            "pdf" => ExportStyle::Pdf,
            _ => ExportStyle::Office,
        }
    }
}

/// One export target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportFormat {
    pub mime: &'static str,
    pub extension: &'static str,
}

const PDF: ExportFormat = ExportFormat {
    mime: "application/pdf",
    extension: "pdf",
};

/// The export of a Google type, or `None` for types that cannot be exported.
pub fn export_format(google_mime: &str, style: ExportStyle) -> Option<ExportFormat> {
    let office = match google_mime {
        "application/vnd.google-apps.document" => ExportFormat {
            mime: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            extension: "docx",
        },
        "application/vnd.google-apps.spreadsheet" => ExportFormat {
            mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            extension: "xlsx",
        },
        "application/vnd.google-apps.presentation" => ExportFormat {
            mime: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            extension: "pptx",
        },
        "application/vnd.google-apps.drawing" => ExportFormat {
            mime: "image/png",
            extension: "png",
        },
        _ => return None,
    };
    Some(match style {
        ExportStyle::Office => office,
        ExportStyle::Pdf => PDF,
    })
}

/// What a node's bytes are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// Stored bytes (`alt=media`). `size` is unknown for shortcuts until
    /// their target is fetched.
    Blob { size: Option<u64> },
    /// A Google document, exported on read.
    Export(ExportFormat),
}

/// Which collection a folder's children are listed from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Corpus {
    /// My Drive and items shared with the user.
    User,
    /// One shared drive.
    Drive(String),
    /// Anywhere (a shortcut's target folder may live in any drive).
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeKind {
    Folder(Corpus),
    File(Content),
}

/// A listed item with its display name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// The ID to read or list (a shortcut's target).
    pub id: String,
    pub name: String,
    pub kind: NodeKind,
    /// The MIME type of what reads return.
    pub mime: Option<String>,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub version: Option<String>,
    /// A shortcut's own ID.
    pub shortcut: Option<String>,
}

impl Node {
    /// The node for `file`, named after it (not yet sanitized or made
    /// unique); `None` for items that cannot be shown.
    pub fn from_file(file: &DriveFile, style: ExportStyle) -> Option<Node> {
        let (id, mime, shortcut) = match &file.shortcut_details {
            Some(s) if file.mime_type == SHORTCUT_MIME => (
                s.target_id.clone(),
                s.target_mime_type.as_str(),
                Some(file.id.clone()),
            ),
            _ if file.mime_type == SHORTCUT_MIME => return None,
            _ => (file.id.clone(), file.mime_type.as_str(), None),
        };
        let mut name = file.name.clone();
        let (kind, node_mime, version) = if mime == FOLDER_MIME {
            let corpus = match (&file.drive_id, &shortcut) {
                (_, Some(_)) => Corpus::All,
                (Some(drive), None) => Corpus::Drive(drive.clone()),
                (None, None) => Corpus::User,
            };
            (NodeKind::Folder(corpus), None, file.version.clone())
        } else if let Some(format) = export_format(mime, style) {
            name = format!("{name}.{}", format.extension);
            let version = file
                .version
                .as_ref()
                .map(|v| format!("{v}.{}", format.extension));
            (
                NodeKind::File(Content::Export(format)),
                Some(format.mime.to_owned()),
                version,
            )
        } else if mime.starts_with("application/vnd.google-apps.") {
            return None;
        } else {
            let size = match shortcut {
                Some(_) => None,
                None => Some(
                    file.size
                        .as_deref()
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0),
                ),
            };
            let version = file.md5_checksum.clone().or_else(|| file.version.clone());
            (
                NodeKind::File(Content::Blob { size }),
                Some(mime.to_owned()),
                version,
            )
        };
        Some(Node {
            id,
            name,
            kind,
            mime: node_mime,
            created: file.created_time.clone(),
            modified: file.modified_time.clone(),
            version,
            shortcut,
        })
    }

    pub fn is_folder(&self) -> bool {
        matches!(self.kind, NodeKind::Folder(_))
    }

    /// The node's entry. Exports have no size: Drive knows none until a
    /// document is exported.
    pub fn entry(&self) -> Entry {
        let size = match &self.kind {
            NodeKind::Folder(_) => None,
            NodeKind::File(Content::Blob { size }) => *size,
            NodeKind::File(Content::Export(_)) => None,
        };
        let mut extra = vec![("gdrive.id".to_owned(), self.id.clone())];
        if let Some(shortcut) = &self.shortcut {
            extra.push(("gdrive.shortcut".to_owned(), shortcut.clone()));
        }
        Entry {
            name: self.name.clone(),
            kind: if self.is_folder() {
                EntryKind::Directory
            } else {
                EntryKind::File
            },
            flags: EntryFlags::READONLY,
            size,
            modified: self.modified.as_deref().and_then(parse_rfc3339),
            created: self.created.as_deref().and_then(parse_rfc3339),
            version: self.version.clone(),
            mime: self.mime.clone(),
            symlink_target: None,
            extra,
        }
    }
}

/// A directory that is not a Drive folder (`My Drive` is the folder `root`).
pub fn virtual_dir(name: &str) -> Entry {
    Entry {
        flags: EntryFlags::READONLY,
        ..Entry::dir(name)
    }
}

/// A timestamp for sorting duplicates: missing ones sort last.
pub fn created_key(node: &Node) -> &str {
    node.created.as_deref().unwrap_or("~")
}

#[cfg(test)]
pub(crate) fn sample(id: &str, name: &str, mime: &str) -> DriveFile {
    DriveFile {
        id: id.into(),
        name: name.into(),
        mime_type: mime.into(),
        size: Some("11".into()),
        created_time: Some("2024-01-01T00:00:00Z".into()),
        modified_time: Some("2024-01-02T00:00:00.5Z".into()),
        md5_checksum: (mime != FOLDER_MIME).then(|| format!("md5-{id}")),
        version: Some("7".into()),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_drive_types() {
        let blob =
            Node::from_file(&sample("f1", "a.txt", "text/plain"), ExportStyle::Office).unwrap();
        assert_eq!(blob.kind, NodeKind::File(Content::Blob { size: Some(11) }));
        let entry = blob.entry();
        assert_eq!(entry.size, Some(11));
        assert_eq!(entry.version.as_deref(), Some("md5-f1"));
        assert_eq!(entry.mime.as_deref(), Some("text/plain"));
        assert_eq!(entry.modified.map(|t| t.nanos), Some(500_000_000));

        let folder =
            Node::from_file(&sample("d1", "Docs", FOLDER_MIME), ExportStyle::Office).unwrap();
        assert_eq!(folder.kind, NodeKind::Folder(Corpus::User));
        assert!(matches!(folder.entry().kind, EntryKind::Directory));

        let mut in_drive = sample("d2", "Team", FOLDER_MIME);
        in_drive.drive_id = Some("0A".into());
        let node = Node::from_file(&in_drive, ExportStyle::Office).unwrap();
        assert_eq!(node.kind, NodeKind::Folder(Corpus::Drive("0A".into())));

        let doc = sample("g1", "Plan", "application/vnd.google-apps.document");
        let node = Node::from_file(&doc, ExportStyle::Office).unwrap();
        assert_eq!(node.name, "Plan.docx");
        assert_eq!(node.version.as_deref(), Some("7.docx"));
        assert_eq!(node.entry().size, None);
        let node = Node::from_file(&doc, ExportStyle::Pdf).unwrap();
        assert_eq!(node.name, "Plan.pdf");
        assert_eq!(node.mime.as_deref(), Some("application/pdf"));

        let form = sample("x", "Survey", "application/vnd.google-apps.form");
        assert!(Node::from_file(&form, ExportStyle::Office).is_none());
    }

    #[test]
    fn shortcuts_stand_for_their_target() {
        let mut s = sample("s1", "Link", SHORTCUT_MIME);
        s.shortcut_details = Some(ShortcutDetails {
            target_id: "t1".into(),
            target_mime_type: FOLDER_MIME.into(),
        });
        let node = Node::from_file(&s, ExportStyle::Office).unwrap();
        assert_eq!(
            (node.id.as_str(), node.shortcut.as_deref()),
            ("t1", Some("s1"))
        );
        assert_eq!(node.kind, NodeKind::Folder(Corpus::All));

        s.shortcut_details = Some(ShortcutDetails {
            target_id: "t2".into(),
            target_mime_type: "image/png".into(),
        });
        let node = Node::from_file(&s, ExportStyle::Office).unwrap();
        assert_eq!(node.kind, NodeKind::File(Content::Blob { size: None }));

        s.shortcut_details = None;
        assert!(Node::from_file(&s, ExportStyle::Office).is_none());
    }
}
