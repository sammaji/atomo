//! `atomo-plugin.json`: the manifest model and its static validation.
//!
//! A manifest describes everything the host needs without running plugin code.
//! This crate checks what can be checked from one manifest alone (IDs, versions,
//! prefixes, extension-point definitions). Cross-plugin checks (dependencies,
//! cycles, contribution schemas) belong to the kernel's registry build.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

pub use semver::{Version, VersionReq};

/// The host API version plugins declare compatibility with in `engines.atomo`.
pub const HOST_API_VERSION: &str = "0.1.0";

/// Kernel-owned extension points have no owner prefix.
pub const KERNEL_POINTS: &[&str] = &["commands", "settings"];

#[derive(Debug, Clone, thiserror::Error, PartialEq)]
pub enum ManifestError {
    #[error("manifest is not valid JSON or has the wrong shape: {0}")]
    Parse(String),
    #[error("{field}: {message}")]
    Invalid { field: String, message: String },
}

fn invalid(field: impl Into<String>, message: impl Into<String>) -> ManifestError {
    ManifestError::Invalid {
        field: field.into(),
        message: message.into(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub manifest_version: u32,
    pub id: String,
    pub version: String,
    pub display_name: String,
    pub description: String,
    #[serde(default)]
    pub publisher: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    pub engines: Engines,
    #[serde(default)]
    pub backend: Option<Backend>,
    #[serde(default)]
    pub frontend: Option<Frontend>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, String>,
    #[serde(default)]
    pub optional_dependencies: BTreeMap<String, String>,
    #[serde(default)]
    pub extension_points: BTreeMap<String, ExtensionPointDef>,
    #[serde(default)]
    pub services: Services,
    #[serde(default)]
    pub activation_events: Vec<String>,
    #[serde(default)]
    pub permissions: Permissions,
    /// Keyed by extension point ID: `commands`, `settings`, or `<owner-id>/<name>`.
    #[serde(default)]
    pub contributes: BTreeMap<String, Value>,
    #[serde(default)]
    pub enabled_api_proposals: Vec<String>,
    #[serde(default)]
    pub l10n: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Engines {
    pub atomo: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum BackendRuntime {
    Native,
    Wasm,
    Process,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum FrontendRuntime {
    InRealm,
    Sandbox,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Backend {
    pub runtime: BackendRuntime,
    #[serde(default)]
    pub module: Option<String>,
    #[serde(default)]
    pub implements: Vec<String>,
    #[serde(default)]
    pub concurrency: Option<Concurrency>,
    #[serde(default)]
    pub limits: Option<BackendLimits>,
}

/// How many calls a backend may serve at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Concurrency {
    Serial,
    Parallel,
}

/// Resource limits a backend asks for; the host clamps them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackendLimits {
    #[serde(default, rename = "memoryMiB")]
    pub memory_mib: Option<u64>,
    #[serde(default)]
    pub call_timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Frontend {
    pub runtime: FrontendRuntime,
    /// Path of the single-file ESM bundle. In-realm (core) plugins are bundled
    /// with the shell, so this is informational for them.
    #[serde(default)]
    pub module: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Cardinality {
    One,
    Many,
}

/// How a plugin ranks against others contributing to the same thing, so
/// which plugin wins is never accidental.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Resolution {
    All,
    Ranked,
    Exclusive,
    Chain,
    Federated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtensionPointDef {
    pub description: String,
    /// JSON Schema for the contributed value: inline, or a path inside the package.
    #[serde(default)]
    pub schema: Option<Value>,
    #[serde(default = "many")]
    pub cardinality: Cardinality,
    pub resolution: Resolution,
    #[serde(default)]
    pub contract: Option<String>,
}

fn many() -> Cardinality {
    Cardinality::Many
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Services {
    #[serde(default)]
    pub provides: Vec<ServiceRef>,
    #[serde(default)]
    pub consumes: Vec<ServiceRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceRef {
    pub id: String,
    #[serde(default)]
    pub contract: Option<String>,
    #[serde(default)]
    pub optional: bool,
}

/// Standing grants only, enforced by the kernel's capability broker.
/// Each entry is `{id, <scope>…, reason}`: `id` is a right (`fs.read`,
/// `fs.write`, `fs.create`, `net`, `exec`, `secrets`); the scope is `paths` (paths, `~/…`, `file://` URIs
/// or globs), `hosts` or `binaries` (`exec` only: program names looked up
/// on `PATH`, or absolute paths). `required` needs consent at install;
/// `optional` may be requested at runtime with an in-context prompt.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    #[serde(default)]
    pub required: Vec<Value>,
    #[serde(default)]
    pub optional: Vec<Value>,
}

/// A declared command (kernel point `commands`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct CommandDecl {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub icon: Option<String>,
    /// Which half implements it. Defaults to the backend when the plugin has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub handler: Option<Half>,
    /// JSON Schema for the arguments; the kernel validates them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "unknown")]
    pub args: Option<Value>,
    /// When-clause; the command is disabled (not hidden) when false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub enablement: Option<String>,
    /// Hidden from the palette (still usable from menus and keybindings).
    #[serde(default)]
    pub hidden: bool,
    /// Intent grants the handler needs, minted by the kernel over the
    /// invocation's resources only for trusted gestures: `selection:read`,
    /// `selection:write`, `selection:create-siblings`, `picked:read|write`,
    /// `dropped:read`, `opened:read|write`, `location:read|write` (the folder
    /// the user is in), `mount:<id>`. See [`is_valid_access`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub access: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Half {
    Backend,
    Frontend,
}

/// Is `token` a valid intent-access declaration?
pub fn is_valid_access(token: &str) -> bool {
    match token {
        "selection:read"
        | "selection:write"
        | "selection:create-siblings"
        | "picked:read"
        | "picked:write"
        | "dropped:read"
        | "opened:read"
        | "opened:write"
        | "location:read"
        | "location:write" => true,
        _ => token.strip_prefix("mount:").is_some_and(|id| {
            !id.is_empty()
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        }),
    }
}

/// Is `program` a valid `binaries` entry of the `exec` permission: a bare
/// program name (looked up on the trusted `PATH` when run) or an absolute
/// path? Relative paths, globs, `.`/`..` segments and control characters
/// are refused so an entry names exactly one program; a bare name has no
/// whitespace either (`git --version` is not a program).
pub fn is_valid_binary(program: &str) -> bool {
    let bare = !program.contains(['/', '\\'])
        && program != "."
        && program != ".."
        && !program.contains(char::is_whitespace);
    let absolute = std::path::Path::new(program).is_absolute()
        && !program
            .split(['/', '\\'])
            .any(|seg| seg == "." || seg == "..");
    !program.is_empty()
        && program.trim() == program
        && !program.contains(char::is_control)
        && !program.contains(['*', '?', '['])
        && (bare || absolute)
}

/// `exec` must name its programs; `binaries` belongs to `exec` only.
fn validate_binaries(id: &str, p: &Value) -> Result<(), String> {
    let binaries = p.get("binaries").and_then(Value::as_array);
    match (id, binaries) {
        ("exec", None) => Err("`exec` must list the programs it runs in `binaries`".into()),
        ("exec", Some(list)) if list.is_empty() => {
            Err("`exec` must list the programs it runs in `binaries`".into())
        }
        ("exec", Some(list)) => match list
            .iter()
            .filter_map(Value::as_str)
            .find(|b| !is_valid_binary(b))
        {
            Some(bad) => Err(format!(
                "`exec`: `{bad}` is neither a program name nor an absolute path"
            )),
            None => Ok(()),
        },
        (_, Some(_)) => Err(format!("`{id}`: only `exec` takes `binaries`")),
        (_, None) => Ok(()),
    }
}

/// Plugin IDs are `publisher.name`: lowercase `[a-z0-9-]` segments joined by dots.
pub fn is_valid_plugin_id(id: &str) -> bool {
    let mut segments = 0;
    for seg in id.split('.') {
        segments += 1;
        if seg.is_empty()
            || seg.starts_with('-')
            || !seg
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return false;
        }
    }
    segments >= 2
}

fn is_valid_point_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric())
}

/// `true` if `id` is `prefix` or starts with `prefix.` (command and setting IDs).
pub fn has_prefix(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// Short namespace of a first-party plugin (`atomo.workbench` → `workbench`).
/// Core plugins may use it for setting keys and event topics.
pub fn short_namespace(plugin_id: &str) -> Option<&str> {
    plugin_id.strip_prefix("atomo.")
}

/// Split an extension point ID into `(owner, name)`. Kernel points have no owner.
pub fn split_point(point: &str) -> Option<(Option<&str>, &str)> {
    if KERNEL_POINTS.contains(&point) {
        return Some((None, point));
    }
    let (owner, name) = point.split_once('/')?;
    (is_valid_plugin_id(owner) && is_valid_point_name(name)).then_some((Some(owner), name))
}

impl Manifest {
    /// Parse and statically validate one manifest.
    pub fn parse(json: &str) -> Result<Manifest, ManifestError> {
        let manifest: Manifest =
            serde_json::from_str(json).map_err(|e| ManifestError::Parse(e.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Commands declared under the kernel point `commands`.
    pub fn commands(&self) -> Vec<CommandDecl> {
        self.contributes
            .get("commands")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default()
    }

    /// Setting schemas declared under the kernel point `settings` (key → JSON Schema).
    pub fn settings(&self) -> BTreeMap<String, Value> {
        self.contributes
            .get("settings")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default()
    }

    /// Whether `key` (a setting key or event topic) is in this plugin's namespace.
    pub fn owns_name(&self, key: &str) -> bool {
        has_prefix(key, &self.id) || short_namespace(&self.id).is_some_and(|ns| has_prefix(key, ns))
    }

    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.manifest_version != 1 {
            return Err(invalid("manifestVersion", "must be 1"));
        }
        if !is_valid_plugin_id(&self.id) {
            return Err(invalid(
                "id",
                format!(
                    "`{}` is not `publisher.name` (lowercase [a-z0-9-] segments)",
                    self.id
                ),
            ));
        }
        Version::parse(&self.version).map_err(|e| invalid("version", e.to_string()))?;
        VersionReq::parse(&self.engines.atomo)
            .map_err(|e| invalid("engines.atomo", e.to_string()))?;
        if self.display_name.trim().is_empty() {
            return Err(invalid("displayName", "must not be empty"));
        }
        for (field, deps) in [
            ("dependencies", &self.dependencies),
            ("optionalDependencies", &self.optional_dependencies),
        ] {
            for (id, range) in deps {
                if !is_valid_plugin_id(id) {
                    return Err(invalid(field, format!("`{id}` is not a plugin ID")));
                }
                if id == &self.id {
                    return Err(invalid(field, "a plugin cannot depend on itself"));
                }
                VersionReq::parse(range)
                    .map_err(|e| invalid(format!("{field}.{id}"), e.to_string()))?;
            }
        }
        for name in self.extension_points.keys() {
            if !is_valid_point_name(name) {
                return Err(invalid(
                    "extensionPoints",
                    format!("`{name}` must be alphanumeric, starting with a letter"),
                ));
            }
        }
        for point in self.contributes.keys() {
            if split_point(point).is_none() {
                return Err(invalid(
                    "contributes",
                    format!("`{point}` is not `commands`, `settings` or `<owner-id>/<name>`"),
                ));
            }
        }
        if let Some(value) = self.contributes.get("commands") {
            let commands: Vec<CommandDecl> = serde_json::from_value(value.clone())
                .map_err(|e| invalid("contributes.commands", e.to_string()))?;
            let mut seen = std::collections::HashSet::new();
            for c in &commands {
                // Prefixing prevents squatting and collisions.
                if !has_prefix(&c.id, &self.id) || c.id == self.id {
                    return Err(invalid(
                        "contributes.commands",
                        format!("command `{}` must be prefixed with `{}.`", c.id, self.id),
                    ));
                }
                if !seen.insert(&c.id) {
                    return Err(invalid(
                        "contributes.commands",
                        format!("`{}` declared twice", c.id),
                    ));
                }
                if let Some(bad) = c.access.iter().find(|a| !is_valid_access(a)) {
                    return Err(invalid(
                        "contributes.commands",
                        format!("`{}`: unknown access `{bad}`", c.id),
                    ));
                }
                if c.handler == Some(Half::Frontend) && self.frontend.is_none() {
                    return Err(invalid(
                        "contributes.commands",
                        format!(
                            "`{}` has a frontend handler but the plugin has no frontend",
                            c.id
                        ),
                    ));
                }
            }
        }
        for (field, list) in [
            ("permissions.required", &self.permissions.required),
            ("permissions.optional", &self.permissions.optional),
        ] {
            for p in list {
                let id = p.get("id").and_then(Value::as_str).unwrap_or("");
                let ok = !id.is_empty()
                    && id.split('.').all(|s| {
                        !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
                    });
                if !ok {
                    return Err(invalid(field, format!("{p} needs an `id` naming a right")));
                }
                for key in ["paths", "hosts", "binaries"] {
                    if let Some(v) = p.get(key) {
                        let strings = v.as_array().is_some_and(|a| {
                            a.iter().all(|x| x.as_str().is_some_and(|s| !s.is_empty()))
                        });
                        if !strings {
                            return Err(invalid(
                                field,
                                format!("`{id}`: `{key}` must be an array of strings"),
                            ));
                        }
                    }
                }
                validate_binaries(id, p).map_err(|e| invalid(field, e))?;
            }
        }
        if let Some(value) = self.contributes.get("settings") {
            let settings: BTreeMap<String, Value> = serde_json::from_value(value.clone())
                .map_err(|e| invalid("contributes.settings", e.to_string()))?;
            for key in settings.keys() {
                if !self.owns_name(key) || key == &self.id {
                    return Err(invalid(
                        "contributes.settings",
                        format!("setting `{key}` must be prefixed with `{}.`", self.id),
                    ));
                }
            }
        }
        Ok(())
    }

    /// The half that implements `command` when the declaration doesn't say.
    pub fn default_handler(&self) -> Half {
        if self.backend.is_some() || self.frontend.is_none() {
            Half::Backend
        } else {
            Half::Frontend
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base() -> Value {
        json!({
            "manifestVersion": 1,
            "id": "acme.image-tools",
            "version": "1.4.2",
            "displayName": "Image Tools",
            "description": "Convert images",
            "engines": { "atomo": "^0.1.0" },
            "frontend": { "runtime": "sandbox", "module": "frontend/index.js" },
            "contributes": {
                "commands": [{ "id": "acme.image-tools.convert", "title": "Convert" }],
                "settings": { "acme.image-tools.quality": { "type": "integer", "default": 85 } },
                "atomo.workbench/menus": { "resource/context": [{ "command": "acme.image-tools.convert" }] }
            }
        })
    }

    fn parse(v: Value) -> Result<Manifest, ManifestError> {
        Manifest::parse(&v.to_string())
    }

    #[test]
    fn valid_manifest() {
        let m = parse(base()).unwrap();
        assert_eq!(m.commands()[0].id, "acme.image-tools.convert");
        assert_eq!(m.settings().len(), 1);
        assert_eq!(m.default_handler(), Half::Frontend);
    }

    #[test]
    fn ids() {
        for ok in ["acme.sftp", "atomo.fs-local", "a.b.c", "x1.y-2"] {
            assert!(is_valid_plugin_id(ok), "{ok}");
        }
        for bad in ["acme", "Acme.sftp", "acme..x", "acme.-x", "acme.x_y", ""] {
            assert!(!is_valid_plugin_id(bad), "{bad}");
        }
    }

    #[test]
    fn rejects() {
        let cases: Vec<(&str, Value)> = vec![
            ("id", json!("Bad")),
            ("version", json!("1.0")),
            ("manifestVersion", json!(2)),
        ];
        for (field, value) in cases {
            let mut m = base();
            m[field] = value;
            assert!(parse(m).is_err(), "{field}");
        }

        let mut m = base();
        m["contributes"]["commands"][0]["id"] = json!("other.plugin.convert");
        assert!(
            matches!(parse(m), Err(ManifestError::Invalid { field, .. }) if field == "contributes.commands")
        );

        let mut m = base();
        m["contributes"]["settings"] = json!({ "quality": {} });
        assert!(parse(m).is_err());

        let mut m = base();
        m["contributes"]["nonsense"] = json!([]);
        assert!(parse(m).is_err());

        let mut m = base();
        m["unknownField"] = json!(1);
        assert!(matches!(parse(m), Err(ManifestError::Parse(_))));
    }

    #[test]
    fn access_and_permissions() {
        let mut m = base();
        m["contributes"]["commands"][0]["access"] = json!(["selection:read", "mount:sftp"]);
        m["permissions"] = json!({
            "required": [{ "id": "net", "hosts": ["api.example.com"], "reason": "sync" }],
            "optional": [{ "id": "fs.read", "paths": ["~/Documents/**"] }]
        });
        let parsed = parse(m.clone()).unwrap();
        assert_eq!(
            parsed.commands()[0].access,
            ["selection:read", "mount:sftp"]
        );
        m["contributes"]["commands"][0]["access"] = json!(["everything"]);
        assert!(parse(m.clone()).is_err());
        m["contributes"]["commands"][0]["access"] = json!([]);
        m["permissions"]["required"][0] = json!({ "hosts": ["x"] });
        assert!(parse(m.clone()).is_err(), "permission without id");
        m["permissions"]["required"][0] = json!({ "id": "net", "hosts": "x" });
        assert!(parse(m).is_err(), "scope must be a list");
        assert!(is_valid_access("opened:write") && !is_valid_access("mount:"));
        assert!(is_valid_access("location:read") && is_valid_access("location:write"));
    }

    #[test]
    fn exec_permissions_name_their_programs() {
        let with = |perm: Value| {
            let mut m = base();
            m["permissions"] = json!({ "required": [perm] });
            parse(m)
        };
        assert!(with(json!({ "id": "exec", "binaries": ["git", "/usr/bin/env"] })).is_ok());
        for bad in [
            json!({ "id": "exec" }),
            json!({ "id": "exec", "binaries": [] }),
            json!({ "id": "exec", "binaries": ["./git"] }),
            json!({ "id": "exec", "binaries": ["bin/git"] }),
            json!({ "id": "exec", "binaries": ["/usr/bin/../../tmp/git"] }),
            json!({ "id": "exec", "binaries": ["git --version"] }),
            json!({ "id": "exec", "binaries": ["*"] }),
            json!({ "id": "net", "hosts": ["a.example"], "binaries": ["git"] }),
        ] {
            assert!(with(bad.clone()).is_err(), "{bad}");
        }
        assert!(is_valid_binary("git") && is_valid_binary("/opt/homebrew/bin/git"));
        assert!(is_valid_binary(
            "/Applications/My Tool.app/Contents/MacOS/tool"
        ));
        assert!(!is_valid_binary("/usr/bin/git ") && !is_valid_binary("/usr/bin/\ngit"));
        assert!(!is_valid_binary("..") && !is_valid_binary(""));
    }

    #[test]
    fn core_short_namespace() {
        let mut m = base();
        m["id"] = json!("atomo.workbench");
        m["contributes"] = json!({ "settings": { "workbench.slots": {} } });
        assert!(parse(m).unwrap().owns_name("workbench.slots"));
    }

    #[test]
    fn points() {
        assert_eq!(split_point("commands"), Some((None, "commands")));
        assert_eq!(
            split_point("atomo.vfs/providers"),
            Some((Some("atomo.vfs"), "providers"))
        );
        assert_eq!(split_point("atomo.vfs/"), None);
        assert_eq!(split_point("nope"), None);
    }
}
