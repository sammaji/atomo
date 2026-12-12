//! `atomo.thumbnails-image` (guest): thumbnails for raster images with the
//! pure-Rust `image` codecs. Image files are untrusted input, so the decoder
//! runs sandboxed in a WASM component even though it is memory-safe Rust.
//!
//! The file is read through the host blob with buffered range reads (never
//! copied whole), under decoder limits on dimensions and allocation in
//! addition to the component's memory cap and call deadline. The result is
//! RGBA8; the host encodes, caches and serves it.

use std::io::BufReader;

use atomo_plugin::thumbnails::{Blob, Generator, Image, ImageFormat, Request, ThumbnailError};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};

/// Largest input read (the contribution's `maxSize` is enforced by the host too).
pub const MAX_INPUT: u64 = 64 << 20;
/// Largest decoded edge.
pub const MAX_DIMENSION: u32 = 16_384;
/// Largest decoder allocation (the component's memory cap is the backstop).
pub const MAX_ALLOC: u64 = 384 << 20;

pub struct ImageThumbnails;

/// Decode from any `BufRead + Seek` and fit into `max_w`×`max_h`, honoring
/// EXIF orientation.
pub fn thumbnail<R: std::io::BufRead + std::io::Seek>(
    source: R,
    max_w: u32,
    max_h: u32,
) -> Result<image::RgbaImage, ThumbnailError> {
    let mut reader = ImageReader::new(source)
        .with_guessed_format()
        .map_err(|e| ThumbnailError::Corrupt(e.to_string()))?;
    if reader.format().is_none() {
        return Err(ThumbnailError::UnsupportedFormat);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| ThumbnailError::Corrupt(e.to_string()))?;
    let orientation = decoder.orientation().ok();
    let mut img =
        DynamicImage::from_decoder(decoder).map_err(|e| ThumbnailError::Corrupt(e.to_string()))?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    if img.width() > max_w || img.height() > max_h {
        img = img.thumbnail(max_w, max_h);
    }
    Ok(img.into_rgba8())
}

impl Generator for ImageThumbnails {
    fn generate(req: Request, content: &Blob) -> Result<Image, ThumbnailError> {
        if content.size().is_some_and(|s| s > MAX_INPUT) {
            return Err(ThumbnailError::TooLarge);
        }
        let source = BufReader::with_capacity(64 << 10, content.reader(256 << 10));
        let rgba = thumbnail(source, req.max_width.max(1), req.max_height.max(1))?;
        Ok(Image {
            width: rgba.width(),
            height: rgba.height(),
            format: ImageFormat::Rgba8,
            data: rgba.into_raw(),
        })
    }
}

#[cfg(target_arch = "wasm32")]
atomo_plugin::thumbnails::export!(ImageThumbnails);
