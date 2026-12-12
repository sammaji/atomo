//! The `thumbnailer` kit: valid images within the box,
//! determinism, the input budget, and a corrupt-input corpus. Samples are
//! generated (PNG, JPEG, GIF, BMP, binary PPM); only the formats the
//! plugin's selectors claim (by extension) must produce a thumbnail.

use std::io::Cursor;
use std::sync::Arc;
use std::time::Instant;

use atomo_vfs::Entry;
use image::{DynamicImage, ImageFormat as Fmt, Rgb, RgbImage};

use super::zipgen::Rng;
use super::{case, ensure, is_trap, Report, Subject};
use crate::bindings::thumbnailer::exports::atomo::thumbnails::generator::{
    Image, ImageFormat, Request, ThumbnailError,
};
use crate::convert::to_wit;
use crate::imports::BlobState;
use crate::thumbnail::run_generate;
use crate::{GuestError, PluginRuntime, World};

/// A synthetic photo-like image (gradients plus texture).
pub fn photo(w: u32, h: u32, seed: u64) -> RgbImage {
    let mut rng = Rng(seed | 1);
    RgbImage::from_fn(w, h, |x, y| {
        let n = (rng.next_u64() & 0x1f) as u8;
        Rgb([
            ((x * 255 / w.max(1)) as u8).wrapping_add(n),
            ((y * 255 / h.max(1)) as u8).wrapping_add(n / 2),
            (((x ^ y) & 0xff) as u8).wrapping_add(n / 3),
        ])
    })
}

pub fn encode(img: &RgbImage, fmt: Fmt) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    if fmt == Fmt::Pnm {
        // `P6` (binary pixmap), the common PPM; `image` defaults to PAM.
        use image::codecs::pnm::{PnmEncoder, PnmSubtype, SampleEncoding};
        use image::ImageEncoder;
        PnmEncoder::new(&mut out)
            .with_subtype(PnmSubtype::Pixmap(SampleEncoding::Binary))
            .write_image(
                img,
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .expect("encode sample");
        return out.into_inner();
    }
    DynamicImage::ImageRgb8(img.clone())
        .write_to(&mut out, fmt)
        .expect("encode sample");
    out.into_inner()
}

pub struct Bytes(pub Entry, pub Arc<Vec<u8>>);

impl atomo_vfs::FileReader for Bytes {
    fn entry(&self) -> &Entry {
        &self.0
    }
    fn read_at(
        &mut self,
        offset: u64,
        len: usize,
    ) -> atomo_vfs::BoxFuture<'_, atomo_vfs::VfsResult<Vec<u8>>> {
        let start = (offset as usize).min(self.1.len());
        let end = start.saturating_add(len).min(self.1.len());
        let out = self.1[start..end].to_vec();
        Box::pin(async move { Ok(out) })
    }
}

/// One `generate` call on in-memory content.
pub async fn generate(
    rt: &Arc<PluginRuntime>,
    name: &str,
    content: Vec<u8>,
    edge: u32,
    budget: Option<u64>,
) -> Result<Result<Image, ThumbnailError>, GuestError> {
    let entry = Entry::file(name, content.len() as u64);
    let size = content.len() as u64;
    let blob = BlobState::new(
        Box::new(Bytes(entry.clone(), Arc::new(content))),
        Some(size),
        budget,
    );
    let req = Request {
        item: to_wit(&entry, None),
        max_width: edge,
        max_height: edge,
        scale: 1.0,
    };
    run_generate(rt, Some(format!("{name}#{size}")), blob, req).await
}

fn check_image(img: &Image, edge: u32) -> Result<(), String> {
    ensure!(
        img.width > 0 && img.height > 0 && img.width <= edge && img.height <= edge,
        "{}×{} does not fit {edge}×{edge}",
        img.width,
        img.height
    );
    if img.format == ImageFormat::Rgba8 {
        ensure!(
            img.data.len() == (img.width * img.height * 4) as usize,
            "rgba8 data has {} bytes",
            img.data.len()
        );
    }
    Ok(())
}

pub async fn run(dir: &std::path::Path) -> Result<Report, String> {
    let subject = Subject::load(dir, &[World::Thumbnailer])?;
    let claimed: Vec<String> = subject
        .manifest
        .contributes
        .get(atomo_thumbnails::GENERATORS_POINT)
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|g| g.pointer("/selector/extensions")?.as_array().cloned())
        .flatten()
        .filter_map(|e| e.as_str().map(str::to_lowercase))
        .collect();
    let mut r = Report {
        kit: "thumbnailer",
        plugin: subject.manifest.id.clone(),
        ..Report::default()
    };
    let s = &subject;
    let photo_img = photo(1200, 800, 7);
    let samples: Vec<(&str, Vec<u8>)> = [
        ("png", Fmt::Png),
        ("jpg", Fmt::Jpeg),
        ("gif", Fmt::Gif),
        ("bmp", Fmt::Bmp),
        ("ppm", Fmt::Pnm),
    ]
    .into_iter()
    .filter(|(ext, _)| claimed.iter().any(|c| c == ext))
    .map(|(ext, fmt)| (ext, encode(&photo_img, fmt)))
    .collect();
    if samples.is_empty() {
        r.notes.push(
            "the plugin claims none of png/jpg/gif/bmp/ppm: only error handling is checked".into(),
        );
    }

    let mut timing = Vec::new();
    case(&mut r, "fits-the-box", || async {
        let rt = s.runtime();
        for (ext, bytes) in &samples {
            for edge in [64, 256] {
                let started = Instant::now();
                let img = generate(&rt, &format!("photo.{ext}"), bytes.clone(), edge, None)
                    .await
                    .map_err(|e| format!("{ext}: {e}"))?
                    .map_err(|e| format!("{ext}: {e:?}"))?;
                timing.push(format!("{ext} 1200×800 → {edge}: {:?}", started.elapsed()));
                check_image(&img, edge).map_err(|e| format!("{ext}: {e}"))?;
            }
        }
        Ok(())
    })
    .await;
    r.notes.extend(timing);

    case(&mut r, "deterministic", || async {
        let rt = s.runtime();
        for (ext, bytes) in &samples {
            let a = generate(&rt, &format!("d.{ext}"), bytes.clone(), 128, None).await;
            let b = generate(&s.runtime(), &format!("d.{ext}"), bytes.clone(), 128, None).await;
            ensure!(
                format!("{a:?}") == format!("{b:?}"),
                "{ext}: two runs differ"
            );
        }
        Ok(())
    })
    .await;

    case(&mut r, "input-budget", || async {
        let rt = s.runtime();
        if let Some((ext, bytes)) = samples.first() {
            let budget = (bytes.len() / 4) as u64;
            match generate(&rt, &format!("b.{ext}"), bytes.clone(), 128, Some(budget)).await {
                Ok(Ok(_)) => return Err("a thumbnail from a quarter of the file".into()),
                Ok(Err(_)) => {}
                Err(e) => ensure!(!is_trap(&e.to_string()), "trapped on a budget: {e}"),
            }
        }
        Ok(())
    })
    .await;

    case(&mut r, "corrupt-corpus", || async {
        let rt = s.runtime();
        let mut rng = Rng(0xc0ffee);
        let mut corpus: Vec<(String, Vec<u8>)> = vec![
            ("empty.png".into(), Vec::new()),
            ("text.jpg".into(), b"not an image at all".to_vec()),
        ];
        for (ext, bytes) in &samples {
            for cut in [8, 64, bytes.len() / 3] {
                corpus.push((
                    format!("cut{cut}.{ext}"),
                    bytes[..cut.min(bytes.len())].to_vec(),
                ));
            }
            for i in 0..12 {
                corpus.push((format!("m{i}.{ext}"), rng.mutate(bytes, 1 + i * 3)));
            }
        }
        // A PNG header claiming 100000×100000 pixels (a decompression bomb).
        let mut bomb = encode(&RgbImage::new(1, 1), Fmt::Png);
        bomb[16..20].copy_from_slice(&100_000u32.to_be_bytes());
        bomb[20..24].copy_from_slice(&100_000u32.to_be_bytes());
        corpus.push(("bomb.png".into(), bomb));
        for (name, bytes) in corpus {
            match generate(&rt, &name, bytes, 128, None).await {
                Ok(Ok(img)) => check_image(&img, 128).map_err(|e| format!("{name}: {e}"))?,
                Ok(Err(_)) => {}
                Err(e) => {
                    ensure!(!is_trap(&e.to_string()), "{name}: {e}");
                }
            }
        }
        Ok(())
    })
    .await;

    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ppm_samples_are_binary_pixmaps() {
        let bytes = encode(&photo(3, 2, 1), Fmt::Pnm);
        assert!(bytes.starts_with(b"P6"), "{:?}", &bytes[..8]);
        assert!(bytes.ends_with(&photo(3, 2, 1).into_raw()));
    }
}
