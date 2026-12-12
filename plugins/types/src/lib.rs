//! `atomo.types`: file types, detection, and the selector language.
//!
//! - **Definitions** (`atomo.types/definitions`, declarative, merged): extension,
//!   filename and glob → MIME type, kind and description. The built-in table is
//!   this plugin's own contribution in `atomo-plugin.json`; other plugins extend
//!   or override it (activation order, later wins: see [`TypeTable`]). Names the
//!   table doesn't know fall back to `mime_guess`.
//! - **Sniffing** ([`sniff`]): pure-Rust magic numbers and shebangs, used only
//!   when the name is unknown or ambiguous.
//! - **Selectors** ([`selector`]): the matching and ranking module every
//!   `ranked` extension point uses (thumbnails, previewers, openers).
//!
//! Service: [`Types`]. Protocol: `types.detect`, `types.definitions`.

mod plugin;
mod service;
mod sniff;
mod table;

pub mod selector;

pub use plugin::{DetectItem, DetectParams, TypesPlugin};
pub use selector::{
    rank, rank_selection, Associations, Candidate, MagicPattern, MatchMode, Priority, Rankable,
    Ranked, ResourceInfo, Selector, SelectorError, Specificity,
};
pub use service::{builtin_definitions, Types};
pub use sniff::{looks_like_text, shebang, sniff, SNIFF_LEN};
pub use table::{mime_matches, TypeDefinition, TypeInfo, TypeKind, TypeTable};

pub const DEFINITIONS_POINT: &str = "atomo.types/definitions";

#[cfg(test)]
mod tests;
