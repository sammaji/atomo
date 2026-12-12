//! Would "open with the default app" *run code*?
//!
//! `atomo.os.open` never launches a program or script silently. When
//! an item would execute, the command fails with `wouldExecute` (listing the
//! items) and the shell turns that into a confirmation that re-invokes the
//! command with `confirmExecute: true` from the user's gesture. Openers ("Open
//! With…" an editor) and reveal are never treated as execution.
//!
//! What counts as executing, per platform:
//! - Extensions the shell runs or installs (`.app`, `.command`, `.exe`, `.bat`,
//!   `.lnk`, `.desktop`, `.AppImage`, …).
//! - On Unix, a file with an execute bit and either no extension or a script
//!   extension (`open`/`xdg-open` would run it). Execute bits alone don't count
//!   for known document extensions: FAT/exFAT/NTFS mounts mark every file
//!   executable, and `README.txt` there opens in an editor.

use std::path::Path;

use crate::platform::Platform;

const MACOS: &[&str] = &[
    "app",
    "command",
    "tool",
    "terminal",
    "workflow",
    "action",
    "pkg",
    "mpkg",
    "prefpane",
    "fileloc",
    "jar",
    "scpt",
    "scptd",
    "applescript",
    "osax",
    "kext",
    "saver",
    "qlgenerator",
];

const WINDOWS: &[&str] = &[
    "exe",
    "com",
    "scr",
    "pif",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "psd1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "ws",
    "msi",
    "msp",
    "msix",
    "msixbundle",
    "appx",
    "appxbundle",
    "msc",
    "cpl",
    "hta",
    "lnk",
    "reg",
    "jar",
    "scf",
    "url",
    "application",
    "appref-ms",
    "settingcontent-ms",
    "library-ms",
    "search-ms",
    "searchconnector-ms",
    "gadget",
    "diagcab",
    "chm",
    "py",
    "pyw",
    "pyz",
    "sct",
    "shb",
    "xbap",
    "inf",
    "vb",
    "cab",
];

const LINUX: &[&str] = &["desktop", "appimage", "run", "jar", "flatpakref", "snap"];

/// Script extensions: with an execute bit, `open`/`xdg-open` may run them.
const SCRIPTS: &[&str] = &[
    "sh", "bash", "zsh", "ksh", "csh", "tcsh", "fish", "py", "pl", "rb", "php", "lua", "js", "mjs",
    "ts", "command", "tool", "bin", "out", "elf",
];

fn ext_lower(name: &str) -> Option<String> {
    let i = name.rfind('.').filter(|&i| i > 0 && i + 1 < name.len())?;
    Some(name[i + 1..].to_ascii_lowercase())
}

/// The decision from the name, kind and execute bit (pure; see the module docs).
pub fn would_execute_parts(platform: Platform, name: &str, is_dir: bool, exec_bit: bool) -> bool {
    let ext = ext_lower(name);
    let listed = |list: &[&str]| ext.as_deref().is_some_and(|e| list.contains(&e));
    if is_dir {
        // Bundles that the OS launches rather than browses.
        return platform == Platform::MacOs
            && listed(&["app", "prefpane", "saver", "workflow", "action"]);
    }
    let dangerous = match platform {
        Platform::MacOs => listed(MACOS),
        Platform::Windows => listed(WINDOWS),
        Platform::Linux => listed(LINUX),
    };
    dangerous || (platform != Platform::Windows && exec_bit && (ext.is_none() || listed(SCRIPTS)))
}

/// Whether opening `path` with its default application would run code.
pub fn would_execute(platform: Platform, path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    // Follow symlinks: the target is what opens.
    let meta = std::fs::metadata(path);
    let is_dir = meta.as_ref().is_ok_and(|m| m.is_dir());
    #[cfg(unix)]
    let exec_bit = {
        use std::os::unix::fs::PermissionsExt;
        meta.as_ref()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    #[cfg(not(unix))]
    let exec_bit = false;
    // A symlink named `notes.txt` pointing at `evil.command` opens the target.
    let target_says = std::fs::canonicalize(path)
        .ok()
        .filter(|t| t.file_name() != path.file_name())
        .is_some_and(|t| {
            let tn = t
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            would_execute_parts(platform, &tn, is_dir, exec_bit)
        });
    target_says || would_execute_parts(platform, &name, is_dir, exec_bit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Platform::*;

    #[test]
    fn by_platform() {
        assert!(would_execute_parts(MacOs, "Foo.app", true, false));
        assert!(!would_execute_parts(MacOs, "Photos", true, false));
        assert!(!would_execute_parts(Linux, "Foo.app", true, false));
        assert!(would_execute_parts(MacOs, "run.command", false, false));
        assert!(would_execute_parts(MacOs, "Installer.PKG", false, false));
        assert!(!would_execute_parts(MacOs, "notes.txt", false, false));
        assert!(would_execute_parts(Windows, "setup.EXE", false, false));
        assert!(would_execute_parts(Windows, "shortcut.lnk", false, false));
        assert!(would_execute_parts(Windows, "x.ps1", false, false));
        assert!(!would_execute_parts(Windows, "x.txt", false, true));
        assert!(would_execute_parts(Linux, "app.desktop", false, false));
        assert!(would_execute_parts(Linux, "Tool.AppImage", false, false));
        assert!(!would_execute_parts(Linux, "run.sh", false, false));
    }

    #[test]
    fn execute_bit() {
        assert!(would_execute_parts(MacOs, "mybinary", false, true));
        assert!(would_execute_parts(Linux, "build.sh", false, true));
        assert!(would_execute_parts(Linux, ".hidden", false, true));
        // exFAT-style: everything executable, documents still open as documents.
        assert!(!would_execute_parts(MacOs, "README.txt", false, true));
        assert!(!would_execute_parts(Linux, "photo.jpg", false, true));
        assert!(!would_execute_parts(Linux, "mybinary", false, false));
    }

    #[cfg(unix)]
    #[test]
    fn on_disk() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("deploy");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        assert!(!would_execute(Linux, &script));
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(would_execute(Linux, &script));
        let doc = dir.path().join("notes.txt");
        std::fs::write(&doc, "hi").unwrap();
        assert!(!would_execute(MacOs, &doc));
        let link = dir.path().join("innocent.txt");
        std::os::unix::fs::symlink(&script, &link).unwrap();
        assert!(would_execute(Linux, &link));
        let app = dir.path().join("Thing.app");
        std::fs::create_dir(&app).unwrap();
        assert!(would_execute(MacOs, &app));
    }
}
