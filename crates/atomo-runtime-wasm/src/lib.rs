//! The `wasm` runtime host: runs plugin backends compiled to WebAssembly
//! components on Wasmtime, in-process.
//!
//! [`WasmHost`] implements the kernel's `RuntimeHost` for plugins with
//! `backend.runtime: "wasm"`. Everything it does to a guest goes through
//! [`PluginRuntime`], so moving guests out of process later only replaces
//! that type.
//!
//! # Activation runs no plugin code
//!
//! 1. Read the component (`backend.module` inside the package directory, or
//!    bytes bundled into the binary with [`WasmHost::bundle`]).
//! 2. **Component check** ([`check`]): exports cover `backend.implements`,
//!    every behavioural contribution has its interface, imports are a subset
//!    of the world's permission set.
//! 3. **Prepare**: load the precompiled artifact from the plugin's cache
//!    directory (keyed by component SHA-256 and engine fingerprint), or
//!    compile it on a background thread (once per install/upgrade), then
//!    link it into an `InstancePre`.
//! 4. **Register lazy proxies** with the platform plugins: a thumbnail
//!    generator per `atomo.thumbnails/generators` contribution, a container
//!    provider per `atomo.vfs/containers` scheme, a file-system provider per
//!    `atomo.vfs/providers` scheme ([`provider`]).
//!
//! # Worlds and what they link
//!
//! See [`check::World`]. The pure worlds (thumbnailer, container provider) import `atomo:host/log`, `atomo:host/blobs` (the
//! blob they are handed) and `atomo:core/types`. The `vfs-provider` world
//! adds `atomo:host/settings`, `atomo:host/http` and `atomo:host/auth`
//! ([`net`]): its own settings, HTTPS to its consented hosts only, and OAuth
//! tokens. Every world gets the deny-by-default WASI subset
//! [`check::WASI_STD`] that Rust std needs; never `wasi:filesystem`,
//! `wasi:sockets` or `wasi:http`.
//!
//! API versions: worlds built against `atomo:*@0.1` (thumbnailer, the 0.1
//! container provider) and `@0.2` (container and
//! file-system providers) are linked side by side, each with its own
//! bindings over one implementation of the host imports ([`bindings`]).

pub mod bindings;
pub mod check;
pub mod container;
pub mod convert;
pub mod engine;
mod health;
mod host;
pub mod imports;
mod limits;
mod linker;
pub mod log;
pub mod net;
pub mod package;
pub mod provider;
pub mod runtime;
pub mod store;
pub mod thumbnail;

#[cfg(feature = "conformance")]
pub mod conformance;

pub use check::{CheckError, World};
pub use engine::{EngineOptions, WasmEngine};
pub use host::{WasmConfig, WasmHost};
pub use limits::Limits;
pub use log::{memory_log, stderr_log, LogSink};
pub use package::{module_path, Package, MAX_COMPONENT_BYTES};
pub use runtime::{GuestError, PluginRuntime, Stats};
pub use store::Quotas;

#[cfg(test)]
mod tests;
