//! The built-in image generator (`atomo.thumbnails.image`). It uses pure-Rust
//! codecs only (`image` without C dependencies), which is what makes decoding
//! untrusted files in the core process acceptable. Decompression bombs are
//! stopped by an input-size cap, decoder [`image::Limits`] (dimensions and
//! allocation) and the pipeline deadline.

use std::io::Cursor;

use image::{DynamicImage, ImageDecoder, ImageReader, Limits};

use crate::{BoxFuture, GenInput, Generator, Thumb, ThumbError};

pub const IMAGE_GENERATOR: &str = "atomo.thumbnails.image";
/// Default input cap (the contribution's `maxSize` overrides it).
pub const DEFAULT_MAX_INPUT: u64 = 64 << 20;
/// Largest decoded edge.
pub const MAX_DIMENSION: u32 = 16_384;
/// Largest decoder allocation.
pub const MAX_ALLOC: u64 = 384 << 20;

pub struct ImageGenerator;

impl Generator for ImageGenerator {
    fn id(&self) -> &str {
        IMAGE_GENERATOR
    }

    fn version(&self) -> u32 {
        1
    }

    fn generate<'a>(&'a self, input: &'a GenInput) -> BoxFuture<'a, Result<Thumb, ThumbError>> {
        Box::pin(async move {
            let limit = input.max_input.unwrap_or(DEFAULT_MAX_INPUT);
            if input.entry.size > limit {
                return Err(ThumbError::TooLarge);
            }
            let bytes = input
                .vfs
                .read_to_end(&input.uri, limit as usize)
                .await
                .map_err(|e| ThumbError::Io(e.to_string()))?;
            let edge = input.edge;
            tokio::task::spawn_blocking(move || render(&bytes, edge))
                .await
                .map_err(|e| ThumbError::Decode(format!("the image decoder crashed: {e}")))?
        })
    }
}

/// Decode `bytes`, honor EXIF orientation, fit into `edge`×`edge` and encode
/// (PNG with alpha, JPEG otherwise).
pub fn render(bytes: &[u8], edge: u32) -> Result<Thumb, ThumbError> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| ThumbError::Decode(e.to_string()))?;
    if reader.format().is_none() {
        return Err(ThumbError::NotApplicable("unknown image format".into()));
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| ThumbError::Decode(e.to_string()))?;
    let orientation = decoder.orientation().ok();
    let mut img =
        DynamicImage::from_decoder(decoder).map_err(|e| ThumbError::Decode(e.to_string()))?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    if img.width() > edge || img.height() > edge {
        img = img.thumbnail(edge, edge);
    }
    let mut out = Cursor::new(Vec::new());
    if img.color().has_alpha() {
        DynamicImage::ImageRgba8(img.into_rgba8())
            .write_with_encoder(image::codecs::png::PngEncoder::new(&mut out))
    } else {
        DynamicImage::ImageRgb8(img.into_rgb8()).write_with_encoder(
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82),
        )
    }
    .map_err(|e| ThumbError::Decode(format!("encoding failed: {e}")))?;
    Ok(Thumb::new(out.into_inner()))
}
