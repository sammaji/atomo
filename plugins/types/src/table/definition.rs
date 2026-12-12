//! The data shapes of the type table: kinds, contributed definitions, detected info.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Coarse presentation category of a type (icons, grouping, `commonMimeGroup`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TypeKind {
    Image,
    Video,
    Audio,
    Text,
    Code,
    Document,
    Archive,
    Font,
    Model,
    Executable,
    Folder,
    Other,
}

impl TypeKind {
    /// The kind implied by a MIME type's top-level type, for types not in the table.
    pub fn from_mime(mime: &str) -> TypeKind {
        match mime.split('/').next().unwrap_or("") {
            "image" => TypeKind::Image,
            "video" => TypeKind::Video,
            "audio" => TypeKind::Audio,
            "text" => TypeKind::Text,
            "font" => TypeKind::Font,
            "model" => TypeKind::Model,
            "inode" => TypeKind::Folder,
            _ => TypeKind::Other,
        }
    }

    pub(super) fn generic_description(self) -> &'static str {
        match self {
            TypeKind::Image => "Image",
            TypeKind::Video => "Video",
            TypeKind::Audio => "Audio",
            TypeKind::Text => "Text document",
            TypeKind::Code => "Source code",
            TypeKind::Document => "Document",
            TypeKind::Archive => "Archive",
            TypeKind::Font => "Font",
            TypeKind::Model => "3D model",
            TypeKind::Executable => "Program",
            TypeKind::Folder => "Folder",
            TypeKind::Other => "File",
        }
    }
}

/// One contribution item to `atomo.types/definitions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct TypeDefinition {
    pub id: String,
    /// Without the leading dot; may be compound (`tar.gz`). Case-insensitive.
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Exact file names (`Dockerfile`). Case-insensitive.
    #[serde(default)]
    pub filenames: Vec<String>,
    /// Globs over the file name (`Dockerfile.*`).
    #[serde(default)]
    pub globs: Vec<String>,
    pub mime: String,
    /// Other MIME spellings that mean this type (`image/x-icon`).
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Subclass-of (`text/x-rust` ⊂ `text/plain`), used by [`TypeTable::is_subtype`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub parent: Option<String>,
    pub kind: TypeKind,
    pub description: String,
}

/// The detected type of one entry. Cheap to clone (reference-counted strings).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TypeInfo {
    #[ts(type = "string")]
    pub mime: Arc<str>,
    pub kind: TypeKind,
    /// The MIME top-level type (`image`, `text`, `inode`…): the selection's `commonMimeGroup`.
    #[ts(type = "string")]
    pub group: Arc<str>,
    #[ts(type = "string")]
    pub description: Arc<str>,
    /// The matched extension, lowercase, without the dot (`tar.gz`); `null` if none.
    #[ts(type = "string | null")]
    pub extension: Option<Arc<str>>,
}
