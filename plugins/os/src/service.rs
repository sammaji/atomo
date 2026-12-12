//! The `atomo.os` service: the commands that launch things, and the
//! applicable openers for a selection.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arc_swap::ArcSwap;
use atomo_kernel::{Invocation, KernelError, KernelResult, RegistrySnapshot};
use atomo_protocol::EntryKind;
use atomo_types::{Associations, ResourceInfo, Types, SNIFF_LEN};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::exec;
use crate::launch::{self, find_program, Launcher};
use crate::openers::{openers_from, rank_openers, Opener, OpenerInfo};
use crate::platform::{self, uri_to_path, Platform};
use crate::resolver::AppResolver;

/// Opening more items than this at once needs `confirmMany` (Finder asks too).
pub const MANY_ITEMS: usize = 16;
/// Reveal at most this many items (one file-manager window each on some platforms).
const MAX_REVEAL: usize = 32;

/// The error codes this plugin adds to the kernel's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OsError {
    /// Launching needs a trusted user gesture.
    GestureRequired,
    /// Opening would run a program; the shell asks and retries with `confirmExecute`.
    WouldExecute,
    /// More than [`MANY_ITEMS`] items; the shell asks and retries with `confirmMany`.
    TooMany,
    NotLocal,
    NotInstalled,
    Unsupported,
    LaunchFailed,
}

impl OsError {
    fn code(self) -> &'static str {
        match self {
            OsError::GestureRequired => "gestureRequired",
            OsError::WouldExecute => "wouldExecute",
            OsError::TooMany => "tooMany",
            OsError::NotLocal => "notLocal",
            OsError::NotInstalled => "notInstalled",
            OsError::Unsupported => "unsupported",
            OsError::LaunchFailed => "launchFailed",
        }
    }

    fn with(self, message: impl Into<String>) -> KernelError {
        KernelError::new(self.code(), message)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenArgs {
    #[serde(default)]
    pub confirm_execute: bool,
    #[serde(default)]
    pub confirm_many: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenWithArgs {
    /// Opener ID (from `os.openers`).
    pub app: String,
    #[serde(default)]
    pub confirm_many: bool,
}

/// `os.openers {uris}` and `os.paths {uris}`.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OsUrisParams")]
pub struct UrisParams {
    pub uris: Vec<String>,
}

/// The result of `atomo.os.open` and `atomo.os.openWith`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Opened {
    pub opened: usize,
    /// The opener used (`openWith` only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
}

/// The result of `atomo.os.reveal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Revealed {
    pub revealed: usize,
}

/// The result of `atomo.os.openTerminal`: the folder it opened in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TerminalOpened {
    pub uri: Option<String>,
}

pub struct Os {
    platform: Platform,
    launcher: Arc<dyn Launcher>,
    resolver: Arc<dyn AppResolver>,
    types: Arc<Types>,
    openers: ArcSwap<Vec<Opener>>,
}

impl Os {
    pub fn new(
        platform: Platform,
        launcher: Arc<dyn Launcher>,
        resolver: Arc<dyn AppResolver>,
        types: Arc<Types>,
        openers: Vec<Opener>,
    ) -> Os {
        Os {
            platform,
            launcher,
            resolver,
            types,
            openers: ArcSwap::from_pointee(openers),
        }
    }

    pub fn reload(&self, registry: &RegistrySnapshot) {
        self.openers.store(Arc::new(openers_from(registry)));
    }

    pub fn openers(&self) -> Arc<Vec<Opener>> {
        self.openers.load_full()
    }

    fn require_gesture(inv: &Invocation, what: &str) -> KernelResult<()> {
        if inv.trusted_gesture {
            Ok(())
        } else {
            Err(OsError::GestureRequired.with(format!(
                "{what} launches applications, so it must come from a user action (menu, keybinding, palette, toolbar or double-click)"
            )))
        }
    }

    fn check_count(count: usize, confirmed: bool) -> KernelResult<()> {
        if count > MANY_ITEMS && !confirmed {
            return Err(OsError::TooMany.with(format!("Open {count} items at once?")));
        }
        Ok(())
    }

    /// Native paths of the resources; every one must be a local, existing item.
    fn local_paths(resources: &[String]) -> KernelResult<Vec<PathBuf>> {
        if resources.is_empty() {
            return Err(KernelError::invalid_params("Nothing is selected."));
        }
        resources
            .iter()
            .map(|uri| {
                let path = uri_to_path(uri)
                    .ok_or_else(|| OsError::NotLocal.with(format!("{uri} is not a local file")))?;
                if std::fs::symlink_metadata(&path).is_err() {
                    return Err(KernelError::not_found(format!(
                        "{} does not exist",
                        path.display()
                    )));
                }
                Ok(path)
            })
            .collect()
    }

    fn launch_failed(e: std::io::Error) -> KernelError {
        OsError::LaunchFailed.with(format!("Could not launch the application: {e}"))
    }

    /// `atomo.os.open`: open each item with its default application.
    pub fn open(&self, inv: &Invocation, args: &OpenArgs) -> KernelResult<Opened> {
        Self::require_gesture(inv, "Open")?;
        let paths = Self::local_paths(&inv.resources)?;
        Self::check_count(paths.len(), args.confirm_many)?;
        let executing: Vec<String> = paths
            .iter()
            .filter(|p| exec::would_execute(self.platform, p))
            .map(|p| display_name(p))
            .collect();
        if !executing.is_empty() && !args.confirm_execute {
            let what = if executing.len() == 1 {
                "a program"
            } else {
                "programs"
            };
            return Err(OsError::WouldExecute.with(format!(
                "Opening would run {what}: {}",
                executing.join(", ")
            )));
        }
        for p in &paths {
            self.launcher
                .launch(&launch::open_default(self.platform, p))
                .map_err(Self::launch_failed)?;
        }
        Ok(Opened {
            opened: paths.len(),
            app: None,
        })
    }

    /// `atomo.os.reveal`: select the items in the platform file manager.
    pub fn reveal(&self, inv: &Invocation) -> KernelResult<Revealed> {
        let mut paths = Self::local_paths(&inv.resources)?;
        paths.truncate(MAX_REVEAL);
        for alternatives in launch::reveal(self.platform, &paths) {
            self.launcher
                .launch_first(&alternatives)
                .map_err(Self::launch_failed)?;
        }
        Ok(Revealed {
            revealed: paths.len(),
        })
    }

    /// `atomo.os.openWith {app}`: open the items with a specific opener.
    pub fn open_with(&self, inv: &Invocation, args: &OpenWithArgs) -> KernelResult<Opened> {
        Self::require_gesture(inv, "Open With")?;
        let paths = Self::local_paths(&inv.resources)?;
        Self::check_count(paths.len(), args.confirm_many)?;
        let openers = self.openers();
        let opener = openers
            .iter()
            .find(|o| o.id == args.app)
            .ok_or_else(|| KernelError::not_found(format!("No opener `{}`", args.app)))?;
        let app = opener.app.for_platform(self.platform).ok_or_else(|| {
            OsError::Unsupported.with(format!(
                "{} is not available on {}",
                opener.label,
                self.platform.as_str()
            ))
        })?;
        let resolved = self.resolver.resolve(self.platform, app).ok_or_else(|| {
            OsError::NotInstalled.with(format!("{} is not installed", opener.label))
        })?;
        self.launcher
            .launch_first(&launch::open_with(&resolved, &opener.args, &paths))
            .map_err(Self::launch_failed)?;
        Ok(Opened {
            opened: paths.len(),
            app: Some(opener.id.clone()),
        })
    }

    /// `atomo.os.openTerminal`: a terminal in the selected folder (a file's
    /// parent), or the home folder when nothing is selected.
    pub fn open_terminal(&self, inv: &Invocation) -> KernelResult<TerminalOpened> {
        Self::require_gesture(inv, "Open in Terminal")?;
        let dir = match inv.resources.first() {
            Some(_) => {
                let path = Self::local_paths(&inv.resources[..1])?.remove(0);
                if path.is_dir() {
                    path
                } else {
                    path.parent().map(PathBuf::from).ok_or_else(|| {
                        KernelError::invalid_params(format!(
                            "{} has no parent folder",
                            path.display()
                        ))
                    })?
                }
            }
            None => {
                dirs::home_dir().ok_or_else(|| KernelError::not_found("No home folder is set"))?
            }
        };
        let specs = launch::terminal(
            self.platform,
            &dir,
            std::env::var_os("TERMINAL").as_deref(),
            &find_program,
        );
        if specs.is_empty() {
            return Err(OsError::NotInstalled.with("No terminal application was found"));
        }
        self.launcher
            .launch_first(&specs)
            .map_err(Self::launch_failed)?;
        Ok(TerminalOpened {
            uri: platform::dir_uri(&dir),
        })
    }

    /// `os.openers {uris}`: installed openers applicable to the whole
    /// selection, winner first. Non-local or missing items yield no openers.
    pub fn openers_for(&self, uris: &[String], associations: &Associations) -> Vec<OpenerInfo> {
        struct Item {
            name: String,
            path: String,
            kind: EntryKind,
            size: Option<u64>,
            mime: Arc<str>,
            prefix: Option<Vec<u8>>,
        }
        let openers = self.openers();
        let needs_prefix = openers.iter().any(|o| o.selector.needs_prefix());
        let mut items = Vec::with_capacity(uris.len());
        for uri in uris {
            let Some(path) = uri_to_path(uri) else {
                return vec![];
            };
            let Ok(meta) = std::fs::metadata(&path) else {
                return vec![];
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let is_dir = meta.is_dir();
            let prefix = (needs_prefix && meta.is_file())
                .then(|| read_prefix(&path))
                .flatten();
            let mime = match &prefix {
                Some(p) => self.types.detect_with_prefix(&name, p).mime,
                None => self.types.detect(&name, is_dir).mime,
            };
            items.push(Item {
                kind: if is_dir {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                },
                size: meta.is_file().then_some(meta.len()),
                path: path.to_string_lossy().into_owned(),
                name,
                mime,
                prefix,
            });
        }
        let infos: Vec<ResourceInfo> = items
            .iter()
            .map(|i| {
                let mut r = ResourceInfo::new(&i.name, i.kind)
                    .scheme("file")
                    .path(&i.path)
                    .mime(&i.mime)
                    .types(&self.types);
                r.size = i.size;
                r.prefix = i.prefix.as_deref();
                r
            })
            .collect();
        let platform = self.platform;
        let resolver = &self.resolver;
        rank_openers(&openers, &infos, associations, &|o: &Opener| {
            o.app
                .for_platform(platform)
                .is_some_and(|app| resolver.resolve(platform, app).is_some())
        })
    }
}

fn display_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The first bytes of a file, for content sniffing.
fn read_prefix(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::with_capacity(SNIFF_LEN);
    std::fs::File::open(path)
        .ok()?
        .take(SNIFF_LEN as u64)
        .read_to_end(&mut buf)
        .ok()?;
    Some(buf)
}

/// `os.paths {uris}`: native paths for copying; `null` for non-local URIs.
pub fn native_paths(uris: &[String]) -> Vec<Option<String>> {
    uris.iter()
        .map(|u| uri_to_path(u).map(|p| p.to_string_lossy().into_owned()))
        .collect()
}
