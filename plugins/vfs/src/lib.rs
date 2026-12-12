//! `atomo.vfs`: everything is a URI, served by scheme-keyed providers.
//!
//! # Consuming the VFS
//!
//! Plugins get the [`Vfs`] service (`ctx.service::<Vfs>()`, after declaring a
//! dependency on `atomo.vfs`) and call it with URIs:
//!
//! ```ignore
//! let vfs = ctx.service::<atomo_vfs::Vfs>()?;
//! let dir = vfs.canonicalize("file:///Users/me/Photos/")?;  // file:///Users/me/Photos
//! let entry = vfs.stat(&dir).await?;
//! let target = atomo_vfs::uri::join(&dir, "new.txt")?;       // validates the name
//! vfs.write(&target, b"hi".to_vec(), WriteOptions::create_new()).await?;
//! let record = vfs.trash(&target).await?;                     // keep for undo
//! vfs.restore(&record).await?;
//! ```
//!
//! - **URIs** are canonicalized on entry ([`uri`] documents the canonical form);
//!   compare them with [`Vfs::key`] / [`Vfs::same`], never as raw strings.
//! - **Errors** are the closed set [`VfsError`]; react to [`VfsError::code`].
//! - **Capabilities** ([`Capabilities`]) are checked by the router, which
//!   returns `unsupported` rather than letting a provider guess. Cross-provider
//!   `rename`/`copy` are `unsupported`: the operations engine streams instead
//!   ([`Vfs::open_reader`] + [`Vfs::open_writer`]).
//! - **Writes are atomic**: [`Vfs::open_writer`] → [`VfsWriter::write`]… →
//!   [`VfsWriter::commit`] (or drop / [`VfsWriter::abort`]).
//! - **Changes**: every mutation through the router, and every native watch
//!   event, is broadcast on [`Vfs::changes`] as a [`VfsChange`] (directory,
//!   child name, kind). Watch a directory with [`Vfs::watch`] (reference
//!   counted, never recursive); keep the [`WatchToken`] while it is
//!   displayed. The plugin republishes changes, coalesced, as the
//!   `vfs.changed` kernel event ([`atomo_protocol::VfsChangedEvent`]).
//!
//! # Writing a provider
//!
//! Implement [`Provider`] (all methods but `scheme`, `capabilities`, `list`
//! and `stat` default to `unsupported`), register it with [`Vfs::register`]
//! from your plugin's `activate`, contribute it to `atomo.vfs/providers` in
//! your manifest, and run the conformance kit against it:
//! `atomo_vfs::conformance::run` (cargo feature `conformance`).
//!
//! # Protocol methods (shell ↔ kernel)
//!
//! `vfs.stat {uri}` → `VfsEntry` · `vfs.providers` → `ProviderInfo[]` ·
//! `vfs.canonicalize {uri}` / `vfs.parent {uri}` → `{uri}` ·
//! `vfs.segments {uri}` → `UriSegment[]` (breadcrumbs) · `vfs.containerFor
//! {uri}` → `{uri}` of the container root for an archive file, or `null`
//! ([`container`]). Event: `vfs.changed`.
//!
//! Plugin API (caller-scoped, see [`scoped`]): `vfs.stat`, `vfs.list`,
//! `vfs.read`, `vfs.write`, `vfs.diskUsage` ([`usage`]). Rights `fs.read` /
//! `fs.write` / `fs.create` are defined here for the kernel's broker
//! ([`rights`]).
//!
//! Container providers (`zip:<outer>!/<inner>`, read-only) are
//! [`container::ContainerBackend`]s registered per scheme with
//! [`container::register`].

mod caps;
mod changes;
pub mod container;
mod entry;
mod error;
mod plugin;
mod provider;
pub mod rights;
mod router;
pub mod scoped;
pub mod uri;
pub mod usage;

#[cfg(any(test, feature = "conformance"))]
pub mod conformance;

pub use atomo_protocol::VfsChangeKind as ChangeKind;
pub use caps::Capabilities;
pub use changes::CHANGE_COALESCE;
pub use entry::{version_of, version_of_bytes, Entry, EntryKind};
pub use error::{VfsError, VfsResult};
pub use plugin::{entry_json, VfsPlugin};
pub use provider::{
    blocking, Batch, BatchReceiver, BatchSender, BoxFuture, ChangeSink, CopyOptions, DiskUsage,
    FileReader, FileWriter, Provider, TrashRecord, VfsChange, WatchGuard, WriteMode, WriteOptions,
    BATCH_SIZE, FIRST_BATCH_SIZE, MAX_READ,
};
pub use rights::Access;
pub use router::{Vfs, VfsWriter, WatchToken, CHANGE_CAPACITY};
pub use scoped::{confinement, Confinement, ScopedVfs};
pub use uri::{is_valid_name, NameError, NameRules, Segment};
pub use url::Url;
pub use usage::{UsageFilter, UsageProgress, UsageScan, UsageTree};

#[cfg(test)]
mod tests;
