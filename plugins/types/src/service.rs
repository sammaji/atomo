//! The `atomo.types` service: a swappable type table plus content sniffing.

use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

use arc_swap::ArcSwap;
use atomo_kernel::RegistrySnapshot;
use serde_json::Value;

use crate::sniff::{self, looks_like_text, sniff};
use crate::table::{Source, TypeDefinition, TypeInfo, TypeTable};
use crate::DEFINITIONS_POINT;

/// The `atomo.types` service: a swappable [`TypeTable`] plus content sniffing.
pub struct Types {
    table: ArcSwap<TypeTable>,
}

impl std::fmt::Debug for Types {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Types")
            .field("definitions", &self.table.load().definitions().len())
            .finish()
    }
}

impl Types {
    pub fn new(definitions: impl IntoIterator<Item = TypeDefinition>) -> Types {
        Types {
            table: ArcSwap::from_pointee(TypeTable::new(definitions)),
        }
    }

    /// The built-in table only (this plugin's own contribution). Handy in tests.
    pub fn builtin() -> Types {
        Types::new(builtin_definitions().iter().cloned())
    }

    /// The merged table from a registry snapshot's contributions, in activation order.
    pub fn from_registry(registry: &RegistrySnapshot) -> Types {
        Types::new(definitions_from(registry))
    }

    /// Rebuild from a new registry snapshot (after installs or enable changes).
    pub fn reload(&self, registry: &RegistrySnapshot) {
        self.table
            .store(Arc::new(TypeTable::new(definitions_from(registry))));
    }

    /// The current table. Grab it once per batch to avoid repeated atomic loads.
    pub fn table(&self) -> Arc<TypeTable> {
        self.table.load_full()
    }

    /// Detect from the name alone (per visible row). No allocation for known names.
    pub fn detect(&self, name: &str, is_dir: bool) -> TypeInfo {
        self.table.load().detect(name, is_dir)
    }

    /// Detect a file from its name, confirmed by content when the name is unknown or
    /// ambiguous (`.ts`, `.dat`, no extension). `prefix` should hold up to [`SNIFF_LEN`]
    /// leading bytes. Cache the answer per entry version.
    pub fn detect_with_prefix(&self, name: &str, prefix: &[u8]) -> TypeInfo {
        let table = self.table.load();
        let (info, source) = table.detect_source(name, false);
        if !table.is_ambiguous(&info, source) || prefix.is_empty() {
            return info;
        }
        // A known-but-ambiguous name is only overridden by binary magic, not by a
        // shebang (`#!/usr/bin/env node` on a `.ts` file is still TypeScript).
        let sniffed = match source {
            Source::Table => sniff::sniff_binary(prefix),
            _ => sniff(prefix),
        };
        let sniffed = sniffed.or_else(|| {
            (source == Source::Unknown && looks_like_text(prefix)).then_some("text/plain")
        });
        match sniffed {
            Some(mime) => TypeInfo {
                extension: info.extension,
                ..table.info_for_mime(mime)
            },
            None => info,
        }
    }

    /// `mime` is `of` or a subtype (aliases, `parent` chain); `of` may be `image/*` or `*/*`.
    pub fn is_subtype(&self, mime: &str, of: &str) -> bool {
        self.table.load().is_subtype(mime, of)
    }

    /// The canonical spelling of a MIME type (resolving aliases), lowercase.
    pub fn canonical_mime<'a>(&self, mime: &'a str) -> Cow<'a, str> {
        let table = self.table.load();
        match table.canonical_mime(mime) {
            Cow::Borrowed(c) if c == mime => Cow::Borrowed(mime),
            other => Cow::Owned(other.into_owned()),
        }
    }

    /// The table's entry for a MIME type (description, kind), or a generic one.
    pub fn info_for_mime(&self, mime: &str) -> TypeInfo {
        self.table.load().info_for_mime(mime)
    }

    /// The merged definitions.
    pub fn definitions(&self) -> Vec<TypeDefinition> {
        self.table.load().definitions().to_vec()
    }
}

/// The built-in definitions from this plugin's manifest, parsed once.
pub fn builtin_definitions() -> &'static [TypeDefinition] {
    static BUILTIN: OnceLock<Vec<TypeDefinition>> = OnceLock::new();
    BUILTIN.get_or_init(|| {
        let manifest: Value =
            serde_json::from_str(include_str!("../atomo-plugin.json")).expect("valid manifest");
        serde_json::from_value(manifest["contributes"][DEFINITIONS_POINT].clone())
            .expect("valid built-in definitions")
    })
}

fn definitions_from(registry: &RegistrySnapshot) -> Vec<TypeDefinition> {
    registry
        .contributions(DEFINITIONS_POINT)
        .iter()
        .filter_map(|c| c.value.as_array())
        .flatten()
        // The registry validated the schema; anything still unparsable is skipped.
        .filter_map(|v| serde_json::from_value(v.clone()).ok())
        .collect()
}
