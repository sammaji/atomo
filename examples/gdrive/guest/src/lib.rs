//! `example.gdrive`: Google Drive as a read-only `gdrive://` file system, a
//! `vfs-provider` WASM component.
//!
//! - [`drive`]: paths ↔ Drive IDs, cached listings, reads and exports.
//! - [`api`]: the Drive v3 calls (pagination, ranged downloads, retries)
//!   over a [`api::Transport`].
//! - [`names`]: valid, unique, stable display names.
//! - [`model`]: Drive file resources → nodes and entries.
//! - [`errors`]: HTTP failures → file-system errors.
//! - [`host`]: the exported provider, over the host's HTTPS and sign-in.
//!
//! Build with `examples/gdrive/build.sh`.

pub mod api;
pub mod drive;
pub mod errors;
pub mod host;
pub mod model;
pub mod names;
pub mod time;

#[cfg(target_arch = "wasm32")]
use host::GoogleDrive;
#[cfg(target_arch = "wasm32")]
atomo_plugin::provider::export!(GoogleDrive);
