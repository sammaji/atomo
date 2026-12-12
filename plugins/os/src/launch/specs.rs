//! What to spawn for open, reveal, open-with and terminal-here. Pure
//! functions of a [`Platform`], so every platform is tested on any host.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::LaunchSpec;
use crate::platform::Platform;

/// Open with the default application.
pub fn open_default(platform: Platform, path: &Path) -> LaunchSpec {
    match platform {
        Platform::MacOs => LaunchSpec::new("open").arg(path),
        // explorer.exe applies the file association (ShellExecute) without a shell.
        Platform::Windows => LaunchSpec::new("explorer.exe").arg(path),
        Platform::Linux => LaunchSpec::new("xdg-open").arg(path),
    }
}

fn file_uri(path: &Path) -> String {
    // Commas would split a dbus-send array; percent-encode them.
    url::Url::from_file_path(path)
        .map(|u| u.to_string().replace(',', "%2C"))
        .unwrap_or_default()
}

/// GVariant string literal with `'` and `\` escaped.
fn gvariant_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if c == '\'' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// Reveal (select) items in the platform file manager; alternatives in order.
pub fn reveal(platform: Platform, paths: &[PathBuf]) -> Vec<Vec<LaunchSpec>> {
    match platform {
        Platform::MacOs => vec![vec![LaunchSpec::new("open").arg("-R").args(paths)]],
        Platform::Windows => paths
            .iter()
            .map(|p| {
                let mut arg = OsString::from("/select,\"");
                arg.push(p.as_os_str());
                arg.push("\"");
                vec![LaunchSpec {
                    raw_args: true,
                    ..LaunchSpec::new("explorer.exe").arg(arg)
                }]
            })
            .collect(),
        Platform::Linux => {
            let uris: Vec<String> = paths.iter().map(|p| file_uri(p)).collect();
            let mut alternatives = vec![
                LaunchSpec::new("dbus-send")
                    .args([
                        "--session",
                        "--print-reply",
                        "--dest=org.freedesktop.FileManager1",
                        "--type=method_call",
                        "/org/freedesktop/FileManager1",
                        "org.freedesktop.FileManager1.ShowItems",
                    ])
                    .arg(format!("array:string:{}", uris.join(",")))
                    .arg("string:")
                    .wait(),
                LaunchSpec::new("gdbus")
                    .args([
                        "call",
                        "--session",
                        "--dest",
                        "org.freedesktop.FileManager1",
                        "--object-path",
                        "/org/freedesktop/FileManager1",
                        "--method",
                        "org.freedesktop.FileManager1.ShowItems",
                    ])
                    .arg(format!(
                        "[{}]",
                        uris.iter()
                            .map(|u| gvariant_str(u))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
                    .arg("''")
                    .wait(),
            ];
            // Last resort: open the (first) parent folder.
            if let Some(parent) = paths.first().and_then(|p| p.parent()) {
                alternatives.push(LaunchSpec::new("xdg-open").arg(parent));
            }
            vec![alternatives]
        }
    }
}

/// How an installed opener application is launched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedApp {
    /// macOS bundle identifier (LaunchServices finds the app).
    BundleId(String),
    /// macOS `.app` path.
    AppPath(PathBuf),
    /// An executable file.
    Binary(PathBuf),
    /// A freedesktop desktop entry: its ID and file.
    Desktop { id: String, file: PathBuf },
}

/// Open `paths` with a specific application; alternatives in order.
pub fn open_with(app: &ResolvedApp, extra: &[String], paths: &[PathBuf]) -> Vec<LaunchSpec> {
    let with_args = |spec: LaunchSpec| {
        if extra.is_empty() {
            spec
        } else {
            spec.arg("--args").args(extra)
        }
    };
    match app {
        ResolvedApp::BundleId(id) => {
            vec![with_args(
                LaunchSpec::new("open").arg("-b").arg(id).args(paths),
            )]
        }
        ResolvedApp::AppPath(p) => {
            vec![with_args(
                LaunchSpec::new("open").arg("-a").arg(p).args(paths),
            )]
        }
        ResolvedApp::Binary(bin) => vec![LaunchSpec::new(bin).args(extra).args(paths)],
        ResolvedApp::Desktop { id, file } => vec![
            LaunchSpec::new("gtk-launch").arg(id).args(paths).wait(),
            LaunchSpec::new("gio")
                .arg("launch")
                .arg(file)
                .args(paths)
                .wait(),
        ],
    }
}

/// Open a terminal in `dir`; alternatives in order. `find` resolves program
/// names on PATH (Linux and Windows only list terminals that exist).
pub fn terminal(
    platform: Platform,
    dir: &Path,
    terminal_env: Option<&OsStr>,
    find: &dyn Fn(&str) -> Option<PathBuf>,
) -> Vec<LaunchSpec> {
    match platform {
        Platform::MacOs => vec![LaunchSpec::new("open").arg("-a").arg("Terminal").arg(dir)],
        Platform::Windows => {
            let mut out = Vec::new();
            if let Some(wt) = find("wt.exe") {
                out.push(LaunchSpec::new(wt).arg("-d").arg(dir));
            }
            out.push(LaunchSpec {
                new_console: true,
                ..LaunchSpec::new("cmd.exe").arg("/K").cwd(dir)
            });
            out
        }
        Platform::Linux => {
            let mut out = Vec::new();
            // `$TERMINAL` is a program name, never a command line: no word splitting.
            if let Some(t) = terminal_env
                .and_then(|t| t.to_str())
                .filter(|t| !t.trim().is_empty() && !t.contains(char::is_whitespace))
            {
                if let Some(bin) = find(t) {
                    out.push(LaunchSpec::new(bin).cwd(dir));
                }
            }
            let mut dir_flag = OsString::from("--working-directory=");
            dir_flag.push(dir.as_os_str());
            let candidates: [(&str, Vec<OsString>); 7] = [
                ("x-terminal-emulator", vec![]),
                ("gnome-terminal", vec![dir_flag.clone()]),
                ("konsole", vec!["--workdir".into(), dir.into()]),
                ("xfce4-terminal", vec![dir_flag]),
                ("kitty", vec!["--directory".into(), dir.into()]),
                ("alacritty", vec!["--working-directory".into(), dir.into()]),
                ("xterm", vec![]),
            ];
            for (name, args) in candidates {
                if let Some(bin) = find(name) {
                    out.push(LaunchSpec::new(bin).args(args).cwd(dir));
                }
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strs(spec: &LaunchSpec) -> Vec<String> {
        std::iter::once(&spec.program)
            .chain(&spec.args)
            .map(|s| s.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn default_open() {
        let p = Path::new("/tmp/a b.txt");
        assert_eq!(
            strs(&open_default(Platform::MacOs, p)),
            ["open", "/tmp/a b.txt"]
        );
        assert_eq!(
            strs(&open_default(Platform::Linux, p)),
            ["xdg-open", "/tmp/a b.txt"]
        );
        assert_eq!(strs(&open_default(Platform::Windows, p))[0], "explorer.exe");
    }

    #[test]
    fn reveal_specs() {
        let paths = vec![PathBuf::from("/a/x,y.txt"), PathBuf::from("/a/it's.txt")];
        let mac = reveal(Platform::MacOs, &paths);
        assert_eq!(
            strs(&mac[0][0]),
            ["open", "-R", "/a/x,y.txt", "/a/it's.txt"]
        );
        let linux = &reveal(Platform::Linux, &paths)[0];
        assert_eq!(linux.len(), 3);
        let dbus = strs(&linux[0]);
        assert_eq!(dbus[0], "dbus-send");
        assert!(
            dbus.contains(&"array:string:file:///a/x%2Cy.txt,file:///a/it's.txt".to_string()),
            "{dbus:?}"
        );
        assert!(linux[0].wait);
        let gdbus = strs(&linux[1]);
        assert!(
            gdbus.contains(&"['file:///a/x%2Cy.txt', 'file:///a/it\\'s.txt']".to_string()),
            "{gdbus:?}"
        );
        assert_eq!(strs(&linux[2]), ["xdg-open", "/a"]);
        let win = reveal(Platform::Windows, &[PathBuf::from("C:\\a b\\c.txt")]);
        assert!(win[0][0].raw_args);
        assert_eq!(
            strs(&win[0][0]),
            ["explorer.exe", "/select,\"C:\\a b\\c.txt\""]
        );
    }

    #[test]
    fn open_with_specs() {
        let paths = [PathBuf::from("/p/a.rs")];
        let b = open_with(
            &ResolvedApp::BundleId("com.microsoft.VSCode".into()),
            &[],
            &paths,
        );
        assert_eq!(
            strs(&b[0]),
            ["open", "-b", "com.microsoft.VSCode", "/p/a.rs"]
        );
        let a = open_with(
            &ResolvedApp::AppPath("/Applications/X.app".into()),
            &["--new".into()],
            &paths,
        );
        assert_eq!(
            strs(&a[0]),
            [
                "open",
                "-a",
                "/Applications/X.app",
                "/p/a.rs",
                "--args",
                "--new"
            ]
        );
        let bin = open_with(
            &ResolvedApp::Binary("/usr/bin/code".into()),
            &["-r".into()],
            &paths,
        );
        assert_eq!(strs(&bin[0]), ["/usr/bin/code", "-r", "/p/a.rs"]);
        let d = open_with(
            &ResolvedApp::Desktop {
                id: "code.desktop".into(),
                file: "/usr/share/applications/code.desktop".into(),
            },
            &[],
            &paths,
        );
        assert_eq!(strs(&d[0]), ["gtk-launch", "code.desktop", "/p/a.rs"]);
        assert_eq!(
            strs(&d[1]),
            [
                "gio",
                "launch",
                "/usr/share/applications/code.desktop",
                "/p/a.rs"
            ]
        );
    }

    #[test]
    fn terminal_specs() {
        let dir = Path::new("/w/proj");
        let find = |n: &str| {
            (n == "konsole" || n == "foot").then(|| PathBuf::from(format!("/usr/bin/{n}")))
        };
        assert_eq!(
            strs(&terminal(Platform::MacOs, dir, None, &find)[0]),
            ["open", "-a", "Terminal", "/w/proj"]
        );
        let linux = terminal(Platform::Linux, dir, Some(OsStr::new("foot")), &find);
        assert_eq!(strs(&linux[0]), ["/usr/bin/foot"]);
        assert_eq!(linux[0].cwd.as_deref(), Some(dir));
        assert_eq!(
            strs(&linux[1]),
            ["/usr/bin/konsole", "--workdir", "/w/proj"]
        );
        // A command line in $TERMINAL is not split or run.
        let linux = terminal(Platform::Linux, dir, Some(OsStr::new("foot -e rm")), &find);
        assert_eq!(linux.len(), 1);
        let win = terminal(Platform::Windows, dir, None, &|_| None);
        assert_eq!(strs(&win[0]), ["cmd.exe", "/K"]);
        assert!(win[0].new_console);
    }
}
