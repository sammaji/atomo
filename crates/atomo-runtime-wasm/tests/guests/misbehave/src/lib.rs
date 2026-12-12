//! A thumbnailer that misbehaves on request, for the runtime host's tests:
//! the entry name picks the behaviour. Rebuild the committed fixture with
//! `scripts/build-wasm-plugins.sh` (→ `tests/fixtures/misbehave.wasm`).

use atomo_plugin::thumbnails::{log, Blob, Generator, Image, ImageFormat, Request, ThumbnailError};

pub struct Misbehave;

impl Generator for Misbehave {
    fn generate(req: Request, content: &Blob) -> Result<Image, ThumbnailError> {
        match req.item.name.as_str() {
            // Epoch deadline.
            "loop" => {
                let mut n: u64 = 0;
                loop {
                    n = std::hint::black_box(n.wrapping_add(1));
                }
            }
            // Memory cap.
            "oom" => {
                let mut hog: Vec<Vec<u8>> = Vec::new();
                loop {
                    hog.push(vec![1u8; 8 << 20]);
                    std::hint::black_box(&hog);
                }
            }
            "panic" => panic!("asked to panic"),
            // Host quota: keep reading far past the per-call byte budget.
            "quota" => {
                for _ in 0..100_000 {
                    if let Err(e) = content.read_at(0, 1 << 20) {
                        return Err(ThumbnailError::Corrupt(format!("quota: {e}")));
                    }
                }
                Ok(pixel(0))
            }
            "log" => {
                for i in 0..10_000 {
                    log::info(&format!("line {i}"));
                }
                Ok(pixel(0))
            }
            "unsupported" => Err(ThumbnailError::UnsupportedFormat),
            _ => {
                let bytes = content.read_all(1 << 20)?;
                Ok(pixel(bytes.first().copied().unwrap_or(0)))
            }
        }
    }
}

pub fn pixel(v: u8) -> Image {
    Image {
        width: 1,
        height: 1,
        format: ImageFormat::Rgba8,
        data: vec![v, v, v, 255],
    }
}

#[cfg(target_arch = "wasm32")]
atomo_plugin::thumbnails::export!(Misbehave);
