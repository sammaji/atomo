//! Host bindings generated from `wit/`: one module per world.
//!
//! `atomo:core/types` is generated once (with the thumbnailer world) and
//! shared by every world, so entries and errors are one Rust type whatever
//! the API version. `atomo:host@0.1` is generated with the thumbnailer world
//! too; `atomo:host@0.2` (log, blobs) with the 0.2 container world, and the
//! networked imports (settings, http, auth) with the provider world. Blobs
//! of both versions are the same host resource, [`BlobState`].
//!
//! Functions are synchronous; guests run on blocking threads.
//!
//! [`BlobState`]: crate::imports::BlobState

pub mod thumbnailer {
    wasmtime::component::bindgen!({
        world: "atomo:thumbnails/thumbnailer",
        path: ["../../wit/core", "../../wit/0.1/host", "../../wit/thumbnails"],
        with: {
            "atomo:host/blobs.blob": crate::imports::BlobState,
        },
    });
}

/// `atomo:vfs/container-provider@0.1.0`.
pub mod container01 {
    wasmtime::component::bindgen!({
        world: "atomo:vfs/container-provider",
        path: ["../../wit/core", "../../wit/0.1/host", "../../wit/0.1/vfs"],
        with: {
            "atomo:core/types": crate::bindings::thumbnailer::atomo::core::types,
            "atomo:host/log": crate::bindings::thumbnailer::atomo::host::log,
            "atomo:host/blobs": crate::bindings::thumbnailer::atomo::host::blobs,
        },
    });
}

/// `atomo:vfs/container-provider@0.2.0`.
pub mod container {
    wasmtime::component::bindgen!({
        world: "atomo:vfs/container-provider",
        path: ["../../wit/core", "../../wit/host", "../../wit/vfs"],
        with: {
            "atomo:core/types": crate::bindings::thumbnailer::atomo::core::types,
            "atomo:host/blobs.blob": crate::imports::BlobState,
        },
    });
}

/// `atomo:vfs/vfs-provider@0.2.0`.
pub mod provider {
    wasmtime::component::bindgen!({
        world: "atomo:vfs/vfs-provider",
        path: ["../../wit/core", "../../wit/host", "../../wit/vfs"],
        with: {
            "atomo:core/types": crate::bindings::thumbnailer::atomo::core::types,
            "atomo:host/log": crate::bindings::container::atomo::host::log,
        },
    });
}

pub use thumbnailer::atomo::core::types::{
    Entry as WitEntry, EntryFlags, EntryKind as WitKind, FsError, Timestamp,
};
pub use thumbnailer::atomo::host::log::Level;
