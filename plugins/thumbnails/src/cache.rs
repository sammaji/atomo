//! Thumbnail keys and caches.
//!
//! - **Key**: `(canonical URI key, entry.version, size bucket × scale,
//!   generatorId@version)` hashed to 32 hex digits ([`thumb_key`]). The same
//!   digest names the disk file and the `atomo-thumb://` URL, so a URL is
//!   immutable: new content means a new key.
//! - **Memory**: a byte-weighted `moka` LRU of encoded thumbnails.
//! - **Disk**: content-addressed files under `<cache>/thumbs/<2 hex>/<key>`,
//!   written atomically (temp + rename), LRU-evicted by mtime (touched on hit)
//!   once over the size cap.
//! - **Negative**: failures per key (thus per generator@version and entry
//!   version), in memory and as empty marker files under `<cache>/fail/`, so
//!   broken files are not retried until they change (freedesktop "fail" cache).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

/// Freedesktop-style size buckets (normal, large, x-large, xx-large).
pub const BUCKETS: [u32; 4] = [128, 256, 512, 1024];
/// Largest output edge in pixels, whatever the bucket × scale.
pub const MAX_EDGE: u32 = 2048;

/// The smallest bucket that fits `size` CSS pixels (the largest if none does).
pub fn bucket(size: u32) -> u32 {
    BUCKETS
        .iter()
        .copied()
        .find(|&b| b >= size)
        .unwrap_or(BUCKETS[BUCKETS.len() - 1])
}

/// Device pixels for a bucket at `scale` (1–3), capped at [`MAX_EDGE`].
pub fn edge(bucket: u32, scale: u32) -> u32 {
    (bucket * scale.clamp(1, 3)).min(MAX_EDGE)
}

/// The cache key / URL path of one thumbnail.
pub fn thumb_key(
    uri_key: &str,
    version: u64,
    bucket: u32,
    scale: u32,
    generator: &str,
    generator_version: u32,
) -> String {
    let mut h = Sha256::new();
    h.update(b"atomo-thumb/1\0");
    h.update(uri_key.as_bytes());
    h.update(format!(
        "\0{version:016x}\0{bucket}x{scale}\0{generator}@{generator_version}"
    ));
    h.finalize()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn is_key(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// An encoded thumbnail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumb {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
}

impl Thumb {
    pub fn new(bytes: Vec<u8>) -> Thumb {
        let content_type = content_type_of(&bytes);
        Thumb {
            bytes,
            content_type,
        }
    }
}

/// The image type of encoded bytes, by magic.
pub fn content_type_of(b: &[u8]) -> &'static str {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "application/octet-stream"
    }
}

pub struct Cache {
    mem: moka::sync::Cache<String, Arc<Thumb>>,
    negative: moka::sync::Cache<String, ()>,
    disk: Option<Disk>,
}

struct Disk {
    thumbs: PathBuf,
    fail: PathBuf,
    max_bytes: AtomicU64,
    /// Bytes on disk, approximately (exact after each eviction scan).
    used: AtomicU64,
    evicting: Arc<AtomicBool>,
}

/// Negative markers older than this are dropped by eviction scans, so a
/// failure is eventually retried even if the file never changes.
const FAIL_TTL: Duration = Duration::from_secs(7 * 24 * 3600);

impl Cache {
    pub fn new(memory_bytes: u64, disk_dir: Option<PathBuf>, disk_max_bytes: u64) -> Cache {
        let disk = disk_dir.map(|dir| Disk {
            thumbs: dir.join("thumbs"),
            fail: dir.join("fail"),
            max_bytes: AtomicU64::new(disk_max_bytes),
            used: AtomicU64::new(0),
            evicting: Arc::new(AtomicBool::new(false)),
        });
        Cache {
            mem: moka::sync::Cache::builder()
                .weigher(|k: &String, v: &Arc<Thumb>| {
                    (k.len() + v.bytes.len()).try_into().unwrap_or(u32::MAX)
                })
                .max_capacity(memory_bytes)
                .build(),
            negative: moka::sync::Cache::new(100_000),
            disk,
        }
    }

    pub fn set_disk_max(&self, bytes: u64) {
        if let Some(d) = &self.disk {
            d.max_bytes.store(bytes, Ordering::Relaxed);
        }
    }

    fn path(dir: &Path, key: &str) -> PathBuf {
        dir.join(&key[..2]).join(key)
    }

    /// In memory or on disk, without reading the file (blocking: one `stat`).
    pub fn contains(&self, key: &str) -> bool {
        self.mem.contains_key(key)
            || self
                .disk
                .as_ref()
                .is_some_and(|d| Self::path(&d.thumbs, key).is_file())
    }

    /// The bytes, promoting a disk hit into memory (blocking).
    pub fn get(&self, key: &str) -> Option<Arc<Thumb>> {
        if !is_key(key) {
            return None;
        }
        if let Some(t) = self.mem.get(key) {
            return Some(t);
        }
        let d = self.disk.as_ref()?;
        let path = Self::path(&d.thumbs, key);
        let bytes = std::fs::read(&path).ok()?;
        // LRU by mtime: a hit makes it young again.
        if let Ok(f) = std::fs::File::options().append(true).open(&path) {
            let _ = f.set_modified(SystemTime::now());
        }
        let t = Arc::new(Thumb::new(bytes));
        self.mem.insert(key.to_owned(), t.clone());
        Some(t)
    }

    /// Store a thumbnail; `persist: false` keeps it in memory only (unknown versions).
    pub fn put(&self, key: &str, thumb: Thumb, persist: bool) {
        let len = thumb.bytes.len() as u64;
        if persist {
            if let Some(d) = &self.disk {
                if write_atomic(&Self::path(&d.thumbs, key), &thumb.bytes).is_ok() {
                    let used = d.used.fetch_add(len, Ordering::Relaxed) + len;
                    if used > d.max_bytes.load(Ordering::Relaxed) {
                        self.evict_in_background();
                    }
                }
            }
        }
        self.mem.insert(key.to_owned(), Arc::new(thumb));
    }

    pub fn is_negative(&self, key: &str) -> bool {
        self.negative.contains_key(key)
            || self.disk.as_ref().is_some_and(|d| {
                let hit = Self::path(&d.fail, key).is_file();
                if hit {
                    self.negative.insert(key.to_owned(), ());
                }
                hit
            })
    }

    /// Record a failure; `persist: false` for transient ones (deadline exceeded).
    pub fn put_negative(&self, key: &str, persist: bool) {
        self.negative.insert(key.to_owned(), ());
        if persist {
            if let Some(d) = &self.disk {
                let _ = write_atomic(&Self::path(&d.fail, key), &[]);
            }
        }
    }

    fn evict_in_background(&self) {
        let Some(d) = &self.disk else { return };
        if d.evicting.swap(true, Ordering::AcqRel) {
            return;
        }
        let (thumbs, fail) = (d.thumbs.clone(), d.fail.clone());
        let max = d.max_bytes.load(Ordering::Relaxed);
        let flag = d.evicting.clone();
        // Not via tokio: `put` is also called from blocking threads.
        std::thread::spawn(move || {
            let _ = evict(&thumbs, &fail, max);
            flag.store(false, Ordering::Release);
        });
    }

    /// Scan the disk cache, evicting the least recently used files down to
    /// 90% of the cap; returns the bytes left. Blocking.
    pub fn evict_now(&self) -> u64 {
        let Some(d) = &self.disk else { return 0 };
        let used = evict(&d.thumbs, &d.fail, d.max_bytes.load(Ordering::Relaxed)).unwrap_or(0);
        d.used.store(used, Ordering::Relaxed);
        used
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().expect("keyed path");
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    std::io::Write::write_all(&mut tmp, bytes)?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn evict(thumbs: &Path, fail: &Path, max: u64) -> std::io::Result<u64> {
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for shard in std::fs::read_dir(thumbs)?.flatten() {
        for f in std::fs::read_dir(shard.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let Ok(meta) = f.metadata() else { continue };
            if meta.is_file() {
                let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                files.push((mtime, meta.len(), f.path()));
            }
        }
    }
    let mut used: u64 = files.iter().map(|f| f.1).sum();
    if used > max {
        let target = max / 10 * 9;
        files.sort_by_key(|f| f.0);
        for (_, len, path) in files {
            if used <= target {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                used -= len;
            }
        }
    }
    let now = SystemTime::now();
    for shard in std::fs::read_dir(fail).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(shard.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let old = f
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| now.duration_since(t).unwrap_or_default() > FAIL_TTL);
            if old {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
    Ok(used)
}
