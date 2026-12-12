//! Conformance kits for WASM plugin packages: `container` and
//! `thumbnailer`. Each kit loads an unpacked plugin
//! directory exactly as the host would (component check included), runs its
//! cases against a fresh instance set per case, and returns a [`Report`].
//! The `vfs` kit lives in `atomo_vfs::conformance`. `tests/kits.rs` runs
//! them against the first-party plugins.
//!
//! A conforming plugin answers hostile and corrupt inputs with error
//! *values*: a trap, deadline or memory overrun on any case is a failure
//! (the host contains it, but the plugin is then backed off and the user
//! sees nothing).

pub mod container;
pub mod targen;
pub mod thumbnailer;
pub mod zipgen;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;

use atomo_kernel::atomo_manifest::Manifest;

use crate::{Package, PluginRuntime, WasmConfig, WasmHost, World};

/// The outcome of one kit.
#[derive(Debug, Default)]
pub struct Report {
    pub kit: &'static str,
    pub plugin: String,
    pub passed: Vec<&'static str>,
    pub failed: Vec<(&'static str, String)>,
    /// Facts worth printing (timings, counts).
    pub notes: Vec<String>,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.failed.is_empty() && !self.passed.is_empty()
    }
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "{} conformance for `{}`", self.kit, self.plugin)?;
        for p in &self.passed {
            writeln!(f, "  ✓ {p}")?;
        }
        for (c, why) in &self.failed {
            writeln!(f, "  ✗ {c}: {why}")?;
        }
        for n in &self.notes {
            writeln!(f, "  · {n}")?;
        }
        write!(
            f,
            "{} passed, {} failed",
            self.passed.len(),
            self.failed.len()
        )
    }
}

/// A loaded package: the host that checked it, its manifest, and a way to
/// get a fresh runtime (clean health) per case.
pub struct Subject {
    pub host: WasmHost,
    pub manifest: Manifest,
    pub package: Package,
}

impl Subject {
    /// Load the package in `dir`, which must implement one of `worlds`.
    pub fn load(dir: &Path, worlds: &[World]) -> Result<Subject, String> {
        let text = std::fs::read_to_string(dir.join("atomo-plugin.json"))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let manifest = Manifest::parse(&text).map_err(|e| e.to_string())?;
        let host = WasmHost::new(WasmConfig::default());
        let package = host.inspect(&manifest, Some(dir))?;
        if !worlds.contains(&package.world) {
            return Err(format!(
                "`{}` implements `{}`, not `{}`",
                manifest.id,
                package.world.name(),
                worlds[0].name()
            ));
        }
        Ok(Subject {
            host,
            manifest,
            package,
        })
    }

    /// A fresh runtime (shares the compiled component).
    pub fn runtime(&self) -> Arc<PluginRuntime> {
        self.host
            .load(&self.package, None, tokio::runtime::Handle::current())
            .expect("engine")
    }
}

/// Did a failure come from a contained trap rather than an error value?
pub fn is_trap(message: &str) -> bool {
    message.contains(" trapped: ")
        || message.contains("call deadline")
        || message.contains("memory limit")
}

pub(crate) async fn case<F, Fut>(report: &mut Report, name: &'static str, f: F)
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    match f().await {
        Ok(()) => report.passed.push(name),
        Err(e) => report.failed.push((name, e)),
    }
}

macro_rules! ensure {
    ($cond:expr, $($fmt:tt)+) => {
        if !$cond {
            return Err(format!($($fmt)+));
        }
    };
}
pub(crate) use ensure;
