//! The OS fallback (`atomo.thumbnails.os`): the lowest-priority generator,
//! for formats our own decoders don't handle (HEIC, PDF, video, RAW, office
//! documents).
//!
//! - **macOS**: Quick Look via `qlmanage -t -s <px> -o <tmp> <path>` (no
//!   shell, separate arguments, killed on deadline or cancellation). Files
//!   carrying `com.apple.quarantine` are skipped: OS thumbnailers run outside
//!   our sandbox and must not see untrusted downloads.
//! - **Linux**: reads an existing freedesktop thumbnail
//!   (`~/.cache/thumbnails/<size>/<md5(uri)>.png`) when its `Thumb::MTime`
//!   matches; nothing is generated.
//! - **Windows**: not implemented yet (would use the shell image factory).
//!
//! Only `file://` resources apply; anything else is "not applicable" and the
//! UI shows the file-type icon.

use crate::{BoxFuture, GenInput, Generator, Thumb, ThumbError};

pub const OS_GENERATOR: &str = "atomo.thumbnails.os";

pub struct OsGenerator {
    /// Quick Look processes are heavy; at most two at a time.
    #[cfg(target_os = "macos")]
    slots: tokio::sync::Semaphore,
}

impl Default for OsGenerator {
    fn default() -> Self {
        OsGenerator {
            #[cfg(target_os = "macos")]
            slots: tokio::sync::Semaphore::new(2),
        }
    }
}

impl Generator for OsGenerator {
    fn id(&self) -> &str {
        OS_GENERATOR
    }

    fn version(&self) -> u32 {
        1
    }

    fn generate<'a>(&'a self, input: &'a GenInput) -> BoxFuture<'a, Result<Thumb, ThumbError>> {
        Box::pin(async move {
            if input.uri.scheme() != "file" || input.entry.placeholder {
                return Err(ThumbError::NotApplicable("not a local file".into()));
            }
            let path = input
                .uri
                .to_file_path()
                .map_err(|_| ThumbError::NotApplicable("no local path".into()))?;
            // SVG can reference external resources and run script: it is only
            // ever rendered in a sandboxed iframe with the network off.
            let ext = path.extension().map(|e| e.to_ascii_lowercase());
            if ext.is_some_and(|e| e == "svg" || e == "svgz") {
                return Err(ThumbError::NotApplicable("SVG".into()));
            }
            self.platform(input, path).await
        })
    }
}

impl OsGenerator {
    #[cfg(target_os = "macos")]
    async fn platform(
        &self,
        input: &GenInput,
        path: std::path::PathBuf,
    ) -> Result<Thumb, ThumbError> {
        let p = path.clone();
        if tokio::task::spawn_blocking(move || quarantined(&p))
            .await
            .unwrap_or(true)
        {
            return Err(ThumbError::NotApplicable("quarantined".into()));
        }
        let _slot = self
            .slots
            .acquire()
            .await
            .map_err(|_| ThumbError::Cancelled)?;
        let tmp = tempfile::tempdir().map_err(|e| ThumbError::Io(e.to_string()))?;
        let status = tokio::process::Command::new("/usr/bin/qlmanage")
            .arg("-t")
            .arg("-s")
            .arg(input.edge.to_string())
            .arg("-o")
            .arg(tmp.path())
            .arg(&path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .status()
            .await
            .map_err(|e| ThumbError::Io(format!("qlmanage: {e}")))?;
        if !status.success() {
            return Err(ThumbError::Decode(format!("qlmanage exited with {status}")));
        }
        let name = path
            .file_name()
            .ok_or_else(|| ThumbError::NotApplicable("no file name".into()))?;
        let mut out_name = name.to_os_string();
        out_name.push(".png");
        let bytes = tokio::fs::read(tmp.path().join(out_name))
            .await
            .map_err(|_| ThumbError::NotApplicable("Quick Look has no thumbnail".into()))?;
        Ok(Thumb::new(bytes))
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    async fn platform(
        &self,
        input: &GenInput,
        _path: std::path::PathBuf,
    ) -> Result<Thumb, ThumbError> {
        let uri = input.uri.to_string();
        let mtime = input.entry.modified_ms.div_euclid(1000);
        let edge = input.edge;
        tokio::task::spawn_blocking(move || freedesktop::lookup(&uri, mtime, edge))
            .await
            .ok()
            .flatten()
            .map(Thumb::new)
            .ok_or_else(|| ThumbError::NotApplicable("no freedesktop thumbnail".into()))
    }

    #[cfg(not(unix))]
    async fn platform(
        &self,
        _input: &GenInput,
        _path: std::path::PathBuf,
    ) -> Result<Thumb, ThumbError> {
        Err(ThumbError::NotApplicable(
            "no OS thumbnailer on this platform".into(),
        ))
    }
}

/// Does `path` carry the quarantine mark (downloaded, not yet trusted)?
/// Errors count as quarantined: fail closed.
#[cfg(target_os = "macos")]
pub fn quarantined(path: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return true;
    };
    let name = c"com.apple.quarantine";
    // SAFETY: valid NUL-terminated strings; a null buffer with size 0 only
    // queries the attribute's size.
    let n = unsafe {
        libc::getxattr(
            c_path.as_ptr(),
            name.as_ptr(),
            std::ptr::null_mut(),
            0,
            0,
            0,
        )
    };
    if n >= 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() != Some(libc::ENOATTR)
}

/// The freedesktop thumbnail cache (read only).
pub mod freedesktop {
    use std::path::PathBuf;

    use md5::{Digest, Md5};

    /// Cache directories by edge, smallest first.
    const DIRS: [(u32, &str); 4] = [
        (128, "normal"),
        (256, "large"),
        (512, "x-large"),
        (1024, "xx-large"),
    ];

    pub fn root() -> Option<PathBuf> {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
            .map(|c| c.join("thumbnails"))
    }

    pub fn file_name(uri: &str) -> String {
        let digest = Md5::digest(uri.as_bytes());
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        format!("{hex}.png")
    }

    /// A valid cached thumbnail for `uri` with `mtime` (seconds): the bucket
    /// fitting `edge` first, then larger ones, then smaller ones.
    pub fn lookup(uri: &str, mtime: i64, edge: u32) -> Option<Vec<u8>> {
        lookup_in(&root()?, uri, mtime, edge)
    }

    pub fn lookup_in(root: &std::path::Path, uri: &str, mtime: i64, edge: u32) -> Option<Vec<u8>> {
        let name = file_name(uri);
        let first = DIRS.iter().position(|(s, _)| *s >= edge).unwrap_or(3);
        let order = (first..DIRS.len()).chain((0..first).rev());
        for i in order {
            let Ok(bytes) = std::fs::read(root.join(DIRS[i].1).join(&name)) else {
                continue;
            };
            if valid(&bytes, uri, mtime) {
                return Some(bytes);
            }
        }
        None
    }

    /// A PNG whose `Thumb::URI` (if present) and `Thumb::MTime` match.
    pub fn valid(png: &[u8], uri: &str, mtime: i64) -> bool {
        let Some(mut rest) = png.strip_prefix(b"\x89PNG\r\n\x1a\n".as_slice()) else {
            return false;
        };
        let mut mtime_ok = false;
        while rest.len() >= 12 {
            let len = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
            let kind = &rest[4..8];
            let Some(data) = rest.get(8..8 + len) else {
                return false;
            };
            if kind == b"tEXt" {
                if let Some(nul) = data.iter().position(|&b| b == 0) {
                    let (key, value) = (&data[..nul], &data[nul + 1..]);
                    match key {
                        b"Thumb::MTime" => {
                            mtime_ok = std::str::from_utf8(value)
                                .ok()
                                .and_then(|v| v.trim().parse::<i64>().ok())
                                == Some(mtime);
                        }
                        b"Thumb::URI" if value != uri.as_bytes() => return false,
                        _ => {}
                    }
                }
            }
            if kind == b"IEND" {
                break;
            }
            rest = &rest[(12 + len).min(rest.len())..];
        }
        mtime_ok
    }
}
