//! The Rust guest SDK for WASM plugins.
//!
//! Bindings are generated with `wit-bindgen` from the WIT packages in `wit/`,
//! one module per world. A plugin enables **exactly one** world
//! feature (each generated world embeds its component type into the binary,
//! and the component would import and export the union of them):
//!
//! | Feature | Module | World | Implement |
//! |---|---|---|---|
//! | `thumbnailer` | [`thumbnails`] | `atomo:thumbnails/thumbnailer@0.1.0` | `thumbnails::Generator` |
//! | `container` | [`container`] | `atomo:vfs/container-provider@0.2.0` | `container::{Container, ArchiveImpl, EntriesImpl}` |
//! | `vfs-provider` | [`provider`] | `atomo:vfs/vfs-provider@0.2.0` | `provider::{Provider, EntriesImpl, WriterImpl}` |
//!
//! ```ignore
//! use atomo_plugin::thumbnails::{self, Generator, Request, Image, ImageFormat, ThumbnailError, Blob};
//!
//! struct Mine;
//! impl Generator for Mine {
//!     fn generate(req: Request, content: &Blob) -> Result<Image, ThumbnailError> {
//!         let bytes = content.read_all(64 << 20).map_err(ThumbnailError::from)?;
//!         // decode, fit into req.max_width × req.max_height…
//!         # unimplemented!()
//!     }
//! }
//! thumbnails::export!(Mine);
//! ```
//!
//! Build with `cargo build --target wasm32-wasip2 --release`; the output is a
//! component. Pure worlds (thumbnailer, container) get no
//! filesystem, no network and no environment: the content they work on
//! arrives as a [`Blob`](thumbnails::Blob) the host minted for this call.
//! Helpers: `Blob::read_all` (with a budget), `Blob::reader` (`Read + Seek`,
//! buffered range reads), the `log` functions, and conversions from
//! `FsError`.
//!
//! The `vfs-provider` world serves a URI scheme of its own (a cloud drive)
//! and may reach the network through the host: see [`provider`] for
//! `http::get`/`http::post`, `auth::token` and `settings::get`.
//!
//! The crate also compiles for the host (no world enabled, or for tests):
//! imports then panic if called.

#![allow(clippy::too_many_arguments)]

pub mod json;
pub mod uri;

/// Entry constructors, logging and error conversions for one world's bindings.
#[allow(unused_macros)]
macro_rules! base_helpers {
    ($types:path, $log:path) => {
        use $log as log_mod;
        use $types as types_mod;

        pub use types_mod::{Entry, EntryFlags, EntryKind, FsError, Timestamp};

        impl From<std::io::Error> for FsError {
            fn from(e: std::io::Error) -> Self {
                FsError::Io(e.to_string())
            }
        }

        /// Structured logging into the plugin's channel (rate-limited by the host).
        pub mod log {
            pub use super::log_mod::Level;

            pub fn log(level: Level, message: &str) {
                super::log_mod::log(level, message, &[]);
            }
            pub fn debug(message: &str) {
                log(Level::Debug, message)
            }
            pub fn info(message: &str) {
                log(Level::Info, message)
            }
            pub fn warn(message: &str) {
                log(Level::Warn, message)
            }
            pub fn error(message: &str) {
                log(Level::Error, message)
            }
        }

        impl Entry {
            /// A file entry with only a name and a size.
            pub fn file(name: impl Into<String>, size: u64) -> Entry {
                Entry {
                    name: name.into(),
                    kind: EntryKind::File,
                    flags: EntryFlags::empty(),
                    size: Some(size),
                    modified: None,
                    created: None,
                    version: None,
                    mime: None,
                    symlink_target: None,
                    extra: Vec::new(),
                }
            }

            /// A directory entry.
            pub fn dir(name: impl Into<String>) -> Entry {
                Entry {
                    kind: EntryKind::Directory,
                    size: None,
                    ..Entry::file(name, 0)
                }
            }
        }
    };
}

/// `Blob::read_all`, `Blob::reader` and [`BlobReader`] for one world's blobs.
#[allow(unused_macros)]
macro_rules! blob_helpers {
    ($blobs:path) => {
        use $blobs as blobs_mod;

        pub use blobs_mod::Blob;

        /// Largest range requested per host call by the helpers.
        pub const READ_CHUNK: u32 = 1 << 20;

        impl Blob {
            /// The whole content, failing `PermissionDenied`-style with
            /// `FsError::Io` if it exceeds `budget` bytes.
            pub fn read_all(&self, budget: u64) -> Result<Vec<u8>, FsError> {
                if let Some(size) = self.size() {
                    if size > budget {
                        return Err(FsError::Io(format!(
                            "content is {size} bytes, budget {budget}"
                        )));
                    }
                }
                let mut out = Vec::with_capacity(self.size().unwrap_or(0) as usize);
                loop {
                    let chunk = self.read_at(out.len() as u64, READ_CHUNK)?;
                    if chunk.is_empty() {
                        return Ok(out);
                    }
                    out.extend_from_slice(&chunk);
                    if out.len() as u64 > budget {
                        return Err(FsError::Io(format!(
                            "content exceeds the budget of {budget} bytes"
                        )));
                    }
                }
            }

            /// A buffered `Read + Seek` view (range reads of `chunk` bytes).
            pub fn reader(&self, chunk: u32) -> BlobReader<&Blob> {
                BlobReader::new(self, chunk)
            }
        }

        /// `Read + Seek` over a [`Blob`] (borrowed, or owned through any
        /// `Deref<Target = Blob>` such as `Rc<Blob>`); reads are served from
        /// a buffer of one range read.
        pub struct BlobReader<B> {
            blob: B,
            pos: u64,
            buf: Vec<u8>,
            buf_at: u64,
            chunk: u32,
        }

        impl<B: std::ops::Deref<Target = Blob>> BlobReader<B> {
            pub fn new(blob: B, chunk: u32) -> Self {
                BlobReader {
                    blob,
                    pos: 0,
                    buf: Vec::new(),
                    buf_at: 0,
                    chunk: chunk.max(512),
                }
            }
        }

        impl<B: std::ops::Deref<Target = Blob>> std::io::Read for BlobReader<B> {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                if out.is_empty() {
                    return Ok(0);
                }
                let end = self.buf_at + self.buf.len() as u64;
                if self.pos < self.buf_at || self.pos >= end {
                    // Large reads bypass the buffer.
                    let want = (out.len() as u64)
                        .max(self.chunk as u64)
                        .min(u32::MAX as u64) as u32;
                    self.buf = self
                        .blob
                        .read_at(self.pos, want)
                        .map_err(|e| std::io::Error::other(e.to_string()))?;
                    self.buf_at = self.pos;
                    if self.buf.is_empty() {
                        return Ok(0);
                    }
                }
                let start = (self.pos - self.buf_at) as usize;
                let n = (self.buf.len() - start).min(out.len());
                out[..n].copy_from_slice(&self.buf[start..start + n]);
                self.pos += n as u64;
                Ok(n)
            }
        }

        impl<B: std::ops::Deref<Target = Blob>> std::io::Seek for BlobReader<B> {
            fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
                let size = || {
                    self.blob
                        .size()
                        .ok_or_else(|| std::io::Error::other("blob size unknown"))
                };
                let next = match to {
                    std::io::SeekFrom::Start(n) => Some(n),
                    std::io::SeekFrom::End(d) => size()?.checked_add_signed(d),
                    std::io::SeekFrom::Current(d) => self.pos.checked_add_signed(d),
                };
                self.pos = next.ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek before start")
                })?;
                Ok(self.pos)
            }
        }
    };
}

/// `atomo:thumbnails/thumbnailer@0.1.0`.
#[cfg(feature = "thumbnailer")]
pub mod thumbnails {
    #[doc(hidden)]
    pub mod bindings {
        wit_bindgen::generate!({
            world: "atomo:thumbnails/thumbnailer",
            path: ["../../wit/core", "../../wit/0.1/host", "../../wit/thumbnails"],
            generate_all,
            pub_export_macro: true,
            export_macro_name: "export_thumbnailer",
            default_bindings_module: "atomo_plugin::thumbnails::bindings",
        });
    }
    #[doc(hidden)]
    pub use bindings::*;

    base_helpers!(bindings::atomo::core::types, bindings::atomo::host::log);
    blob_helpers!(bindings::atomo::host::blobs);

    pub use bindings::exports::atomo::thumbnails::generator::{
        Guest as Generator, Image, ImageFormat, Request, ThumbnailError,
    };

    /// `thumbnails::export!(MyGenerator);`
    pub use bindings::export_thumbnailer as export;

    impl From<FsError> for ThumbnailError {
        fn from(e: FsError) -> Self {
            ThumbnailError::Corrupt(e.to_string())
        }
    }
}

/// `atomo:vfs/container-provider@0.2.0`.
#[cfg(feature = "container")]
pub mod container {
    #[doc(hidden)]
    pub mod bindings {
        wit_bindgen::generate!({
            world: "atomo:vfs/container-provider",
            path: ["../../wit/core", "../../wit/host", "../../wit/vfs"],
            generate_all,
            pub_export_macro: true,
            export_macro_name: "export_container",
            default_bindings_module: "atomo_plugin::container::bindings",
        });
    }
    #[doc(hidden)]
    pub use bindings::*;

    base_helpers!(bindings::atomo::core::types, bindings::atomo::host::log);
    blob_helpers!(bindings::atomo::host::blobs);

    pub use bindings::exports::atomo::vfs::container::{
        Archive, Entries, Guest as Container, GuestArchive as ArchiveImpl,
        GuestEntries as EntriesImpl,
    };

    /// `container::export!(MyContainer);` where `MyContainer: Container` names
    /// its `type Archive` and `type Entries`.
    pub use bindings::export_container as export;
}

/// `atomo:vfs/vfs-provider@0.2.0`: a file-system provider for a URI scheme
/// of the plugin's own, typically backed by a web API.
///
/// ```ignore
/// use atomo_plugin::provider::{self, auth, http, Entry, FsError, Provider, ProviderCaps};
///
/// struct Drive;
/// impl Provider for Drive {
///     type Entries = Listing;
///     type Writer = provider::NoWriter;
///     fn capabilities() -> ProviderCaps { ProviderCaps::RANDOM_ACCESS }
///     fn stat(target: String) -> Result<Entry, FsError> {
///         let path = provider::uri::path_segments(&target)?;
///         let token = auth::token("acme.drive.google")?;
///         let res = http::get(&format!("https://api.example.com/files/{}", path.join("/")),
///                             &[("authorization", &format!("Bearer {token}"))])?;
///         // parse res.body…
///         # unimplemented!()
///     }
///     // list, read; write/create_dir/rename/delete return Err(FsError::Unsupported)
///     # fn list(_: String) -> Result<provider::Entries, FsError> { unimplemented!() }
///     # fn read(_: String, _: u64, _: u32) -> Result<Vec<u8>, FsError> { unimplemented!() }
/// }
/// provider::export!(Drive);
/// ```
///
/// - [`http`](provider::http): `get`, `post` and `fetch` reach only the hosts
///   the manifest's `net` permission names (and the user consented to);
///   everything else fails `HttpError::Denied`.
/// - [`auth`](provider::auth): `token(provider)` returns a fresh OAuth access
///   token for a provider the plugin declares in `atomo.auth/providers`, or
///   `AuthError::NotSignedIn` until the user signs in through the plugin's
///   frontend (`auth.authorize`).
/// - [`settings`](provider::settings): the plugin's own settings, as JSON or
///   decoded (`string`, `bool`).
/// - [`uri`]: percent-decoded path segments of the URIs the host passes in.
#[cfg(feature = "vfs-provider")]
pub mod provider {
    #[doc(hidden)]
    pub mod bindings {
        wit_bindgen::generate!({
            world: "atomo:vfs/vfs-provider",
            path: ["../../wit/core", "../../wit/host", "../../wit/vfs"],
            generate_all,
            pub_export_macro: true,
            export_macro_name: "export_vfs_provider",
            default_bindings_module: "atomo_plugin::provider::bindings",
        });
    }
    #[doc(hidden)]
    pub use bindings::*;

    base_helpers!(bindings::atomo::core::types, bindings::atomo::host::log);

    pub use crate::uri;
    pub use bindings::exports::atomo::vfs::provider::{
        Entries, Guest as Provider, GuestEntries as EntriesImpl, GuestWriter as WriterImpl,
        ProviderCaps, WriteMode, Writer,
    };

    /// `provider::export!(MyProvider);` where `MyProvider: Provider` names
    /// its `type Entries` and `type Writer`.
    pub use bindings::export_vfs_provider as export;

    /// A `type Writer` for read-only providers (their `write` returns
    /// `FsError::Unsupported`, so no writer is ever made).
    pub struct NoWriter;

    impl WriterImpl for NoWriter {
        fn write(&self, _: Vec<u8>) -> Result<(), FsError> {
            Err(FsError::Unsupported)
        }
        fn commit(&self) -> Result<Entry, FsError> {
            Err(FsError::Unsupported)
        }
        fn abort(&self) {}
    }

    /// HTTPS through the host, to the plugin's consented hosts only.
    pub mod http {
        use super::bindings::atomo::host::http::fetch as host_fetch;
        pub use super::bindings::atomo::host::http::{HttpError, Request, Response};
        use super::FsError;

        /// Send `req`; redirects are followed by the host.
        pub fn fetch(req: Request) -> Result<Response, HttpError> {
            host_fetch(&req)
        }

        /// `GET url` with extra headers.
        pub fn get(url: &str, headers: &[(&str, &str)]) -> Result<Response, HttpError> {
            fetch(Request::new("GET", url).headers(headers))
        }

        /// `POST url` with extra headers and a body (set `content-type`).
        pub fn post(
            url: &str,
            headers: &[(&str, &str)],
            body: impl Into<Vec<u8>>,
        ) -> Result<Response, HttpError> {
            fetch(Request::new("POST", url).headers(headers).body(body))
        }

        impl Request {
            pub fn new(method: &str, url: &str) -> Request {
                Request {
                    method: method.to_owned(),
                    url: url.to_owned(),
                    headers: Vec::new(),
                    body: None,
                }
            }

            pub fn header(mut self, name: &str, value: &str) -> Request {
                self.headers.push((name.to_owned(), value.to_owned()));
                self
            }

            pub fn headers(self, headers: &[(&str, &str)]) -> Request {
                headers
                    .iter()
                    .fold(self, |req, (name, value)| req.header(name, value))
            }

            /// `authorization: Bearer <token>`.
            pub fn bearer(self, token: &str) -> Request {
                self.header("authorization", &format!("Bearer {token}"))
            }

            pub fn body(mut self, body: impl Into<Vec<u8>>) -> Request {
                self.body = Some(body.into());
                self
            }

            pub fn send(self) -> Result<Response, HttpError> {
                fetch(self)
            }
        }

        impl Response {
            /// 2xx.
            pub fn ok(&self) -> bool {
                (200..300).contains(&self.status)
            }

            /// The first header named `name` (case-insensitive).
            pub fn header(&self, name: &str) -> Option<&str> {
                self.headers
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.as_str())
            }

            /// The body as UTF-8 text.
            pub fn text(&self) -> Result<&str, FsError> {
                std::str::from_utf8(&self.body)
                    .map_err(|_| FsError::Io("the response is not UTF-8 text".into()))
            }

            /// `Err` with the status mapped to an [`FsError`] unless 2xx:
            /// 401/403 → `permission-denied`, 404/410 → `not-found`,
            /// 409/412 → `busy`, 429/5xx → `unavailable`.
            pub fn error_for_status(self) -> Result<Response, FsError> {
                if self.ok() {
                    return Ok(self);
                }
                let detail = || {
                    let text = String::from_utf8_lossy(&self.body);
                    let text: String = text.chars().take(200).collect();
                    format!("HTTP {}: {text}", self.status)
                };
                Err(match self.status {
                    401 | 403 => FsError::PermissionDenied,
                    404 | 410 => FsError::NotFound,
                    409 | 412 => FsError::Busy,
                    429 | 500..=599 => FsError::Unavailable(detail()),
                    _ => FsError::Io(detail()),
                })
            }
        }

        impl From<HttpError> for FsError {
            fn from(e: HttpError) -> Self {
                match e {
                    HttpError::Denied(why) => FsError::Unavailable(format!("not allowed: {why}")),
                    HttpError::Timeout => FsError::Unavailable("the server timed out".into()),
                    HttpError::Network(why) => FsError::Unavailable(why),
                    HttpError::TooLarge => FsError::Io("the response is too large".into()),
                    HttpError::InvalidRequest(why) => FsError::Io(why),
                }
            }
        }
    }

    /// OAuth access tokens, refreshed by the host.
    pub mod auth {
        pub use super::bindings::atomo::host::auth::AuthError;
        use super::FsError;

        /// A fresh access token for `provider` (an `atomo.auth/providers` ID).
        pub fn token(provider: &str) -> Result<String, AuthError> {
            super::bindings::atomo::host::auth::token(provider)
        }

        impl From<AuthError> for FsError {
            fn from(e: AuthError) -> Self {
                match e {
                    AuthError::NotSignedIn => FsError::Unavailable("not signed in".into()),
                    AuthError::UnknownProvider => {
                        FsError::Io("no such sign-in provider in the manifest".into())
                    }
                    AuthError::Failed(why) => FsError::Unavailable(why),
                }
            }
        }
    }

    /// The plugin's own settings.
    pub mod settings {
        /// The value of `key` as JSON text, if set or defaulted.
        pub fn get(key: &str) -> Option<String> {
            super::bindings::atomo::host::settings::get(key)
        }

        /// A string setting.
        pub fn string(key: &str) -> Option<String> {
            get(key).and_then(|j| crate::json::string(&j))
        }

        /// A boolean setting.
        pub fn bool(key: &str) -> Option<bool> {
            get(key).and_then(|j| crate::json::boolean(&j))
        }
    }
}
