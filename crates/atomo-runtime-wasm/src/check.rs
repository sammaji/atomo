//! The component check: before a component is compiled or linked, its
//! exports must cover what the manifest says it `implements` (and every
//! behavioural contribution must have an implementing interface), and its
//! imports must be a subset of what its world allows. A failure names the
//! plugin, the interface and the reason.

use std::fmt;

use wasmparser::{Encoding, Parser, Payload};

/// The worlds this host links. A world is a permission set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum World {
    /// `atomo:thumbnails/thumbnailer@0.1`.
    Thumbnailer,
    /// `atomo:vfs/container-provider@0.1`, for components built against
    /// API 0.1.
    ContainerProvider01,
    /// `atomo:vfs/container-provider@0.2`.
    ContainerProvider,
    /// `atomo:vfs/vfs-provider@0.2`: a networked file-system provider.
    VfsProvider,
}

/// Interfaces a plugin may export, with the version linked, the world that
/// links it and the extension point it serves.
pub const INTERFACES: &[(&str, &str, World, &str)] = &[
    (
        "atomo:thumbnails/generator",
        "0.1.0",
        World::Thumbnailer,
        "atomo.thumbnails/generators",
    ),
    (
        "atomo:vfs/container",
        "0.1.0",
        World::ContainerProvider01,
        "atomo.vfs/containers",
    ),
    (
        "atomo:vfs/container",
        "0.2.0",
        World::ContainerProvider,
        "atomo.vfs/containers",
    ),
    (
        "atomo:vfs/provider",
        "0.2.0",
        World::VfsProvider,
        "atomo.vfs/providers",
    ),
];

/// The WASI 0.2 interfaces `wasm32-wasip2` std may import, linked with a
/// deny-by-default context: no preopens, no environment or arguments, empty
/// stdin, stdout/stderr captured into the plugin's log, a fixed wall clock,
/// deterministic insecure randomness. `wasi:filesystem`, `wasi:sockets` and
/// `wasi:http` are never linked: networked worlds reach the network only
/// through `atomo:host/http`.
pub const WASI_STD: &[&str] = &[
    "wasi:cli/environment",
    "wasi:cli/exit",
    "wasi:cli/stdin",
    "wasi:cli/stdout",
    "wasi:cli/stderr",
    "wasi:cli/terminal-input",
    "wasi:cli/terminal-output",
    "wasi:cli/terminal-stdin",
    "wasi:cli/terminal-stdout",
    "wasi:cli/terminal-stderr",
    "wasi:io/error",
    "wasi:io/poll",
    "wasi:io/streams",
    "wasi:clocks/monotonic-clock",
    "wasi:clocks/wall-clock",
    "wasi:random/random",
    "wasi:random/insecure",
    "wasi:random/insecure-seed",
];

const IMPORTS_0_1: &[(&str, &str)] = &[
    ("atomo:core/types", "0.1.0"),
    ("atomo:host/log", "0.1.0"),
    ("atomo:host/blobs", "0.1.0"),
];

const IMPORTS_CONTAINER: &[(&str, &str)] = &[
    ("atomo:core/types", "0.1.0"),
    ("atomo:host/log", "0.2.0"),
    ("atomo:host/blobs", "0.2.0"),
];

const IMPORTS_PROVIDER: &[(&str, &str)] = &[
    ("atomo:core/types", "0.1.0"),
    ("atomo:host/log", "0.2.0"),
    ("atomo:host/settings", "0.2.0"),
    ("atomo:host/http", "0.2.0"),
    ("atomo:host/auth", "0.2.0"),
];

impl World {
    pub fn name(self) -> &'static str {
        match self {
            World::Thumbnailer => "atomo:thumbnails/thumbnailer@0.1.0",
            World::ContainerProvider01 => "atomo:vfs/container-provider@0.1.0",
            World::ContainerProvider => "atomo:vfs/container-provider@0.2.0",
            World::VfsProvider => "atomo:vfs/vfs-provider@0.2.0",
        }
    }

    /// The interface the component must export, and its version.
    pub fn export(self) -> (&'static str, &'static str) {
        INTERFACES
            .iter()
            .find(|(_, _, w, _)| *w == self)
            .map(|(i, v, _, _)| (*i, *v))
            .expect("every world has an export")
    }

    /// Atomo interfaces the component may import, with their versions
    /// (types-only interfaces included: `use` makes them imports).
    pub fn atomo_imports(self) -> &'static [(&'static str, &'static str)] {
        match self {
            World::Thumbnailer | World::ContainerProvider01 => IMPORTS_0_1,
            World::ContainerProvider => IMPORTS_CONTAINER,
            World::VfsProvider => IMPORTS_PROVIDER,
        }
    }

    /// Whether an import (`ns:pkg/iface@ver`) is linked for this world.
    pub fn allows_import(self, name: &str) -> Result<(), String> {
        let (iface, version) = split_version(name);
        if iface.starts_with("atomo:") {
            let Some((_, provided)) = self.atomo_imports().iter().find(|(i, _)| *i == iface) else {
                return Err(format!(
                    "`{name}` is not part of the `{}` world",
                    self.name()
                ));
            };
            return compatible(version, provided)
                .then_some(())
                .ok_or_else(|| format!("`{name}`: this world links {iface}@{provided}"));
        }
        if iface.starts_with("wasi:") {
            if WASI_STD.contains(&iface) && version.is_some_and(|v| v.starts_with("0.2.")) {
                return Ok(());
            }
            return Err(format!(
                "`{name}` is not linked for plugins (no filesystem, sockets or WASI HTTP)"
            ));
        }
        Err(format!("`{name}` is not provided by this host"))
    }
}

/// `a:b/c@1.2.3` → (`a:b/c`, `Some("1.2.3")`).
pub fn split_version(name: &str) -> (&str, Option<&str>) {
    match name.split_once('@') {
        Some((i, v)) => (i, Some(v)),
        None => (name, None),
    }
}

/// SemVer compatibility as the component model links it: same major, and
/// for 0.x the same minor.
pub fn compatible(version: Option<&str>, provided: &str) -> bool {
    let Some(v) = version else { return false };
    let parts = |s: &str| -> Option<(u64, u64)> {
        let mut it = s.split(['.', '-', '+']);
        Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
    };
    match (parts(v), parts(provided)) {
        (Some((0, a)), Some((0, b))) => a == b,
        (Some((a, _)), Some((b, _))) => a == b,
        _ => false,
    }
}

/// Top-level import and export names of a component binary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Surface {
    pub imports: Vec<String>,
    pub exports: Vec<String>,
}

/// Why a component was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckError {
    /// Not a component (a core module, or not wasm at all).
    NotAComponent(String),
    Malformed(String),
    /// `implements` names nothing this host can link, or several worlds.
    Implements(String),
    MissingExport(String),
    ForbiddenImport {
        import: String,
        reason: String,
    },
    /// A contribution to a behavioural point without an implementing interface.
    Contribution(String),
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CheckError::NotAComponent(m) => write!(f, "not a WebAssembly component: {m}"),
            CheckError::Malformed(m) => write!(f, "malformed component: {m}"),
            CheckError::Implements(m) => write!(f, "backend.implements: {m}"),
            CheckError::MissingExport(i) => {
                write!(
                    f,
                    "the component does not export `{i}` (declared in backend.implements)"
                )
            }
            CheckError::ForbiddenImport { import, reason } => {
                write!(f, "forbidden import {reason} (import `{import}`)")
            }
            CheckError::Contribution(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for CheckError {}

/// Read the top-level imports and exports (nested modules and components are
/// skipped: only the outer surface is linked).
pub fn surface(bytes: &[u8]) -> Result<Surface, CheckError> {
    let mut out = Surface::default();
    // Nested modules and components are parsed inline; track the depth.
    let mut depth = 0usize;
    let mut first = true;
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.map_err(|e| CheckError::Malformed(e.to_string()))?;
        match payload {
            Payload::Version { encoding, .. } if first => {
                if encoding != Encoding::Component {
                    return Err(CheckError::NotAComponent(
                        "a core module; build with `--target wasm32-wasip2` or componentize it"
                            .into(),
                    ));
                }
            }
            Payload::ModuleSection { .. } | Payload::ComponentSection { .. } => depth += 1,
            Payload::End(_) => {
                if depth == 0 {
                    return Ok(out);
                }
                depth -= 1;
            }
            Payload::ComponentImportSection(reader) if depth == 0 => {
                for import in reader {
                    let import = import.map_err(|e| CheckError::Malformed(e.to_string()))?;
                    out.imports.push(import.name.name.to_owned());
                }
            }
            Payload::ComponentExportSection(reader) if depth == 0 => {
                for export in reader {
                    let export = export.map_err(|e| CheckError::Malformed(e.to_string()))?;
                    out.exports.push(export.name.name.to_owned());
                }
            }
            _ => {}
        }
        first = false;
    }
    Err(CheckError::Malformed("truncated".into()))
}

/// The world for a manifest's `backend.implements`.
pub fn world_for(implements: &[String]) -> Result<World, CheckError> {
    let mut world = None;
    for i in implements {
        let (iface, version) = split_version(i);
        let Some((_, _, w, _)) = INTERFACES
            .iter()
            .find(|(name, provided, _, _)| *name == iface && compatible(version, provided))
        else {
            return Err(CheckError::Implements(format!(
                "`{i}` is not an interface this host links (supported: {})",
                INTERFACES
                    .iter()
                    .map(|(n, v, _, _)| format!("{n}@{v}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        };
        if world.is_some_and(|x| x != *w) {
            return Err(CheckError::Implements(
                "one component implements one world (split the plugin)".into(),
            ));
        }
        world = Some(*w);
    }
    world.ok_or_else(|| CheckError::Implements("empty: name the exported interface".into()))
}

/// Behavioural extension points (keys of `contributes`) need an implementing
/// interface; purely declarative ones (settings, types…) don't.
pub fn check_contributions<'a>(
    world: World,
    contributed: impl IntoIterator<Item = &'a String>,
) -> Result<(), CheckError> {
    for point in contributed {
        let mut serving = INTERFACES.iter().filter(|(_, _, _, p)| *p == point);
        if let Some((iface, _, _, _)) = serving.clone().next() {
            if !serving.any(|(_, _, w, _)| *w == world) {
                return Err(CheckError::Contribution(format!(
                    "contributes `{point}` but implements no `{iface}`"
                )));
            }
        }
    }
    Ok(())
}

/// The whole check for one component.
pub fn check(bytes: &[u8], implements: &[String]) -> Result<(World, Surface), CheckError> {
    let world = world_for(implements)?;
    let surface = surface(bytes)?;
    let (iface, version) = world.export();
    let found = surface.exports.iter().any(|e| {
        let (name, v) = split_version(e);
        name == iface && compatible(v, version)
    });
    if !found {
        return Err(CheckError::MissingExport(format!("{iface}@{version}")));
    }
    for import in &surface.imports {
        world
            .allows_import(import)
            .map_err(|reason| CheckError::ForbiddenImport {
                import: import.clone(),
                reason,
            })?;
    }
    Ok((world, surface))
}
