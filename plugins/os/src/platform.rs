//! The desktop platform, where the user's places and volumes are (sidebar
//! "Places" and "Devices"), and `file:` URI ↔ native path conversion.

use std::path::{Path, PathBuf};

use serde::Serialize;
use ts_rs::TS;
use url::Url;

/// The desktop platform. Launch specs take it as a parameter so every
/// platform's command lines can be unit-tested on any host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
}

impl Platform {
    pub fn current() -> Platform {
        if cfg!(target_os = "macos") {
            Platform::MacOs
        } else if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Linux
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Platform::MacOs => "macos",
            Platform::Windows => "windows",
            Platform::Linux => "linux",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OsVolume")]
pub struct Volume {
    pub label: String,
    pub uri: String,
}

/// `os.platform` result. Places are `file:` URIs; absent ones are omitted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OsPlatform")]
pub struct PlatformInfo {
    /// `macos`, `windows` or `linux` (same values as the `os` context key).
    pub os: String,
    /// `std::env::consts::ARCH` (`aarch64`, `x86_64`…).
    pub arch: String,
    pub home_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub desktop_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub documents_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub downloads_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pictures_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub music_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub videos_uri: Option<String>,
    pub volumes: Vec<Volume>,
}

/// A directory's `file:` URI with a trailing slash, if it is absolute.
pub fn dir_uri(path: &Path) -> Option<String> {
    Url::from_directory_path(path).ok().map(String::from)
}

/// A native path from a `file:` URI; `None` for other schemes or non-local hosts.
pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let url = Url::parse(uri).ok()?;
    if url.scheme() != "file" {
        return None;
    }
    url.to_file_path().ok()
}

/// The current machine's places and volumes.
pub fn platform_info() -> PlatformInfo {
    let existing = |p: Option<PathBuf>| p.filter(|p| p.is_dir()).as_deref().and_then(dir_uri);
    let platform = Platform::current();
    PlatformInfo {
        os: platform.as_str().into(),
        arch: std::env::consts::ARCH.into(),
        home_uri: existing(dirs::home_dir()),
        desktop_uri: existing(dirs::desktop_dir()),
        documents_uri: existing(dirs::document_dir()),
        downloads_uri: existing(dirs::download_dir()),
        pictures_uri: existing(dirs::picture_dir()),
        music_uri: existing(dirs::audio_dir()),
        videos_uri: existing(dirs::video_dir()),
        volumes: volumes(platform),
    }
}

fn subdirs(root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return vec![];
    };
    let mut out: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_owned();
            (!name.starts_with('.')).then(|| (name, e.path()))
        })
        .collect();
    out.sort();
    out
}

/// Mounted volumes, sorted by label within each root.
pub fn volumes(platform: Platform) -> Vec<Volume> {
    let to_volume = |(label, path): (String, PathBuf)| {
        // `/Volumes/Macintosh HD` is a symlink to `/`: present it as the root.
        let target = std::fs::canonicalize(&path).unwrap_or(path);
        dir_uri(&target).map(|uri| Volume { label, uri })
    };
    match platform {
        Platform::MacOs => subdirs(Path::new("/Volumes"))
            .into_iter()
            .filter_map(to_volume)
            .collect(),
        Platform::Windows => windows_drives(),
        Platform::Linux => {
            let user = std::env::var("USER").unwrap_or_default();
            let mut roots = Vec::new();
            if !user.is_empty() && !user.contains('/') {
                roots.push(PathBuf::from("/run/media").join(&user));
                roots.push(PathBuf::from("/media").join(&user));
            }
            roots.push(PathBuf::from("/mnt"));
            let mut out: Vec<Volume> = Vec::new();
            for root in roots {
                out.extend(subdirs(&root).into_iter().filter_map(to_volume));
            }
            // `/media/<name>` directly (Debian-style automounts), except the per-user folder.
            out.extend(
                subdirs(Path::new("/media"))
                    .into_iter()
                    .filter(|(name, _)| *name != user)
                    .filter_map(to_volume),
            );
            out.dedup_by(|a, b| a.uri == b.uri);
            out
        }
    }
}

#[cfg(windows)]
fn windows_drives() -> Vec<Volume> {
    // Skip A:/B: (probing a floppy can block).
    (b'C'..=b'Z')
        .filter_map(|d| {
            let root = PathBuf::from(format!("{}:\\", d as char));
            root.is_dir().then(|| {
                dir_uri(&root).map(|uri| Volume {
                    label: format!("{}:", d as char),
                    uri,
                })
            })?
        })
        .collect()
}

#[cfg(not(windows))]
fn windows_drives() -> Vec<Volume> {
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_round_trip() {
        #[cfg(unix)]
        {
            assert_eq!(
                uri_to_path("file:///tmp/a%20b.txt"),
                Some(PathBuf::from("/tmp/a b.txt"))
            );
            assert_eq!(
                dir_uri(Path::new("/tmp/a b")).as_deref(),
                Some("file:///tmp/a%20b/")
            );
            let p = PathBuf::from("/x/ü #?.txt");
            let uri = Url::from_file_path(&p).unwrap().to_string();
            assert_eq!(uri_to_path(&uri), Some(p));
        }
        assert_eq!(uri_to_path("sftp://host/a"), None);
        assert_eq!(uri_to_path("not a uri"), None);
        assert_eq!(dir_uri(Path::new("relative")), None);
    }

    #[test]
    fn platform_shape() {
        let info = platform_info();
        assert_eq!(info.os, Platform::current().as_str());
        assert!(!info.arch.is_empty());
        let v = serde_json::to_value(&info).unwrap();
        assert!(v.get("homeUri").is_some());
        assert!(v["volumes"].is_array());
        if let Some(home) = &info.home_uri {
            assert!(home.starts_with("file:///") && home.ends_with('/'));
        }
        for vol in &info.volumes {
            assert!(vol.uri.starts_with("file:///"), "{vol:?}");
            assert!(!vol.label.is_empty());
        }
    }
}
