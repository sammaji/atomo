//! The thumbnailer adapter: a [`Generator`] registered with
//! `atomo.thumbnails` for each `atomo.thumbnails/generators` contribution of
//! a WASM plugin. The guest gets the request and a blob bounded to the file
//! (and to the contribution's `maxSize`); it never gets a path. The host
//! validates and encodes the result, then caches and serves it as usual.

use std::io::Cursor;
use std::sync::Arc;

use atomo_thumbnails::{BoxFuture, GenInput, Generator, Thumb, ThumbError};
use image::{DynamicImage, RgbaImage};

use crate::bindings::thumbnailer::exports::atomo::thumbnails::generator::{
    Image, ImageFormat, Request, ThumbnailError,
};
use crate::convert::to_wit;
use crate::imports::BlobState;
use crate::runtime::{GuestError, PluginRuntime, Prepared};

/// Largest edge a guest may return (the host asks for at most 3072).
pub const MAX_EDGE: u32 = 4096;

pub struct WasmGenerator {
    id: String,
    version: u32,
    runtime: Arc<PluginRuntime>,
}

impl WasmGenerator {
    pub fn new(id: String, runtime: Arc<PluginRuntime>) -> WasmGenerator {
        // The component's hash is the generator version: a new build
        // invalidates cached thumbnails.
        let s = runtime.sha;
        WasmGenerator {
            id,
            version: u32::from_le_bytes([s[0], s[1], s[2], s[3]]) & 0x7fff_ffff,
            runtime,
        }
    }
}

/// Run the guest's `generate` (fresh instance) and return its raw image.
pub async fn run_generate(
    runtime: &Arc<PluginRuntime>,
    key: Option<String>,
    blob: BlobState,
    req: Request,
) -> Result<Result<Image, ThumbnailError>, GuestError> {
    runtime
        .call(key, move |rt, store, prepared| {
            let Prepared::Thumbnailer(pre) = prepared else {
                unreachable!("world checked at activation")
            };
            let blob = store
                .data_mut()
                .push_blob(blob)
                .map_err(|e| GuestError::Quota {
                    plugin: rt.id.to_string(),
                    message: e.to_string(),
                })?;
            let borrowed = wasmtime::component::Resource::new_borrow(blob.rep());
            let result = rt.execute(store, |store| {
                let instance = pre.instantiate(&mut *store)?;
                instance
                    .atomo_thumbnails_generator()
                    .call_generate(&mut *store, &req, borrowed)
            });
            store.data_mut().drop_blob(blob);
            result
        })
        .await
}

/// Check a guest image and encode it the way the native generator does
/// (PNG with alpha, JPEG otherwise; already-encoded results pass through
/// after a header check).
pub fn encode(img: Image, edge: u32) -> Result<Thumb, ThumbError> {
    let limit = edge.min(MAX_EDGE);
    if img.width == 0 || img.height == 0 || img.width > limit || img.height > limit {
        return Err(ThumbError::Decode(format!(
            "plugin returned a {}×{} image for a {limit}-pixel box",
            img.width, img.height
        )));
    }
    match img.format {
        ImageFormat::Rgba8 => {
            let rgba = RgbaImage::from_raw(img.width, img.height, img.data).ok_or_else(|| {
                ThumbError::Decode("plugin returned rgba8 data of the wrong length".into())
            })?;
            let opaque = rgba.pixels().all(|p| p.0[3] == 255);
            let mut out = Cursor::new(Vec::new());
            let img = DynamicImage::ImageRgba8(rgba);
            if opaque {
                DynamicImage::ImageRgb8(img.into_rgb8()).write_with_encoder(
                    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82),
                )
            } else {
                img.write_with_encoder(image::codecs::png::PngEncoder::new(&mut out))
            }
            .map_err(|e| ThumbError::Decode(format!("encode: {e}")))?;
            Ok(Thumb::new(out.into_inner()))
        }
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Webp => {
            let (w, h) = image::ImageReader::new(Cursor::new(&img.data))
                .with_guessed_format()
                .ok()
                .and_then(|r| r.into_dimensions().ok())
                .ok_or_else(|| ThumbError::Decode("plugin returned an unreadable image".into()))?;
            if w > limit || h > limit {
                return Err(ThumbError::Decode(
                    "plugin returned an oversized image".into(),
                ));
            }
            Ok(Thumb::new(img.data))
        }
    }
}

pub fn thumb_error(e: GuestError) -> ThumbError {
    match e {
        GuestError::Deadline { .. } => ThumbError::Timeout,
        GuestError::BackingOff { .. } | GuestError::Unavailable { .. } => {
            ThumbError::Io(e.to_string())
        }
        other => ThumbError::Decode(other.to_string()),
    }
}

impl Generator for WasmGenerator {
    fn id(&self) -> &str {
        &self.id
    }

    fn version(&self) -> u32 {
        self.version
    }

    fn generate<'a>(&'a self, input: &'a GenInput) -> BoxFuture<'a, Result<Thumb, ThumbError>> {
        Box::pin(async move {
            if let Some(max) = input.max_input {
                if input.entry.size > max {
                    return Err(ThumbError::TooLarge);
                }
            }
            let reader = input
                .vfs
                .open_reader(&input.uri)
                .await
                .map_err(|e| ThumbError::Io(e.to_string()))?;
            let key = format!(
                "{}#{:x}",
                input.vfs.key(&input.uri).unwrap_or_default(),
                input.entry.version
            );
            let blob = BlobState::new(reader, Some(input.entry.size), input.max_input);
            let req = Request {
                item: to_wit(&input.entry, None),
                max_width: input.edge,
                max_height: input.edge,
                scale: 1.0,
            };
            match run_generate(&self.runtime, Some(key), blob, req).await {
                Ok(Ok(img)) => {
                    let edge = input.edge;
                    tokio::task::spawn_blocking(move || encode(img, edge))
                        .await
                        .map_err(|e| ThumbError::Decode(e.to_string()))?
                }
                Ok(Err(ThumbnailError::UnsupportedFormat)) => {
                    Err(ThumbError::NotApplicable("unsupported format".into()))
                }
                Ok(Err(ThumbnailError::TooLarge)) => Err(ThumbError::TooLarge),
                Ok(Err(ThumbnailError::Cancelled)) => Err(ThumbError::Cancelled),
                Ok(Err(ThumbnailError::Corrupt(m))) => Err(ThumbError::Decode(m)),
                Err(e) => Err(thumb_error(e)),
            }
        })
    }
}
