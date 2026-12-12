//! "Open With…" openers (the ranked `atomo.os/openers` extension point).
//!
//! Openers are declarative: a selector plus a per-platform app reference.
//! They rank with `atomo_types`' selector ranking, exactly like thumbnailers
//! and previewers. Only openers whose app is installed are offered (see
//! [`crate::resolver`]).

use atomo_kernel::{RegistrySnapshot, Tier};
use atomo_types::{
    rank_selection, Associations, Priority, Rankable, ResourceInfo, Selector, Specificity,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::platform::Platform;

pub const OPENERS_POINT: &str = "atomo.os/openers";

/// Per-platform application reference.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenerApp {
    /// Bundle ID or absolute `.app` path.
    pub macos: Option<String>,
    /// Executable on PATH or absolute path.
    pub windows: Option<String>,
    /// Desktop file ID (`code.desktop`) or binary on PATH.
    pub linux: Option<String>,
}

impl OpenerApp {
    pub fn for_platform(&self, p: Platform) -> Option<&str> {
        match p {
            Platform::MacOs => self.macos.as_deref(),
            Platform::Windows => self.windows.as_deref(),
            Platform::Linux => self.linux.as_deref(),
        }
    }
}

/// One contribution item to `atomo.os/openers`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Opener {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub icon: Option<String>,
    pub selector: Selector,
    #[serde(default)]
    pub priority: Priority,
    pub app: OpenerApp,
    #[serde(default)]
    pub args: Vec<String>,
    /// The contributing plugin's tier (not part of the contribution).
    #[serde(skip, default = "core_tier")]
    pub tier: Tier,
}

fn core_tier() -> Tier {
    Tier::Core
}

impl Rankable for Opener {
    fn id(&self) -> &str {
        &self.id
    }
    fn selector(&self) -> &Selector {
        &self.selector
    }
    fn priority(&self) -> Priority {
        self.priority
    }
    fn tier(&self) -> Tier {
        self.tier
    }
}

/// Openers from the registry, in activation order; a repeated ID replaces the earlier one.
pub fn openers_from(registry: &RegistrySnapshot) -> Vec<Opener> {
    let mut out: Vec<Opener> = Vec::new();
    for c in registry.contributions(OPENERS_POINT) {
        let tier = registry
            .plugin(&c.plugin)
            .map_or(Tier::Community, |p| p.tier);
        for v in c.value.as_array().into_iter().flatten() {
            let Ok(mut o) = serde_json::from_value::<Opener>(v.clone()) else {
                continue;
            };
            if o.selector.validate().is_err() {
                continue;
            }
            o.tier = tier;
            match out.iter_mut().find(|x| x.id == o.id) {
                Some(slot) => *slot = o,
                None => out.push(o),
            }
        }
    }
    out
}

/// An applicable opener for the selection (`os.openers` result item).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "OsOpener")]
pub struct OpenerInfo {
    pub id: String,
    pub label: String,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The ranking winner (first item).
    pub is_default: bool,
    /// Chosen by the user's `os.openers.associations`.
    pub associated: bool,
    /// How specifically the selector matched; `null` when only associated.
    pub specificity: Option<Specificity>,
}

/// Rank installed openers for a selection, winner first.
pub fn rank_openers(
    openers: &[Opener],
    items: &[ResourceInfo],
    associations: &Associations,
    installed: &dyn Fn(&Opener) -> bool,
) -> Vec<OpenerInfo> {
    rank_selection(openers, items, associations)
        .into_iter()
        .filter(|r| installed(r.candidate))
        .enumerate()
        .map(|(i, r)| OpenerInfo {
            id: r.candidate.id.clone(),
            label: r.candidate.label.clone(),
            icon: r.candidate.icon.clone(),
            is_default: i == 0,
            associated: r.associated,
            specificity: r.specificity,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomo_protocol::EntryKind;
    use atomo_types::Types;
    use serde_json::json;

    fn builtin_openers() -> Vec<Opener> {
        let manifest: serde_json::Value =
            serde_json::from_str(include_str!("../atomo-plugin.json")).unwrap();
        manifest["contributes"][OPENERS_POINT]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| serde_json::from_value(v.clone()).unwrap())
            .collect()
    }

    #[test]
    fn ranks_builtins_for_a_mac() {
        let types = Types::builtin();
        let openers = builtin_openers();
        let mac = |o: &Opener| o.app.macos.is_some();
        let ids = |items: &[ResourceInfo], a: &Associations| {
            rank_openers(&openers, items, a, &mac)
                .into_iter()
                .map(|o| o.id)
                .collect::<Vec<_>>()
        };
        let none = Associations::default();
        let rs = ResourceInfo::new("main.rs", EntryKind::File).types(&types);
        assert_eq!(ids(&[rs], &none), ["atomo.os.vscode", "atomo.os.textedit"]);
        let png = ResourceInfo::new("a.png", EntryKind::File).types(&types);
        assert_eq!(ids(&[png], &none), ["atomo.os.preview"]);
        let dir = ResourceInfo::new("proj", EntryKind::Directory).types(&types);
        assert_eq!(ids(&[dir], &none), ["atomo.os.vscode.folder"]);
        // Mixed selection: no opener applies to all.
        assert!(ids(&[rs, png], &none).is_empty());
        // The user's association goes first.
        let assoc = Associations::new([("*.rs", "atomo.os.textedit")]);
        let ranked = rank_openers(&openers, &[rs], &assoc, &mac);
        assert_eq!(ranked[0].id, "atomo.os.textedit");
        assert!(ranked[0].is_default && ranked[0].associated);
        assert!(!ranked[1].is_default);
    }

    #[test]
    fn registry_merge_and_tiers() {
        let mut snapshot = RegistrySnapshot {
            hash: String::new(),
            plugins: vec![],
            extension_points: vec![],
            contributions: Default::default(),
            commands: vec![],
            settings: Default::default(),
        };
        snapshot.contributions.insert(
            OPENERS_POINT.into(),
            vec![
                atomo_kernel::Contribution {
                    plugin: "atomo.os".into(),
                    value: json!([{ "id": "x", "label": "X", "selector": {}, "app": { "linux": "x" } }]),
                },
                atomo_kernel::Contribution {
                    plugin: "acme.y".into(),
                    value: json!([
                        { "id": "x", "label": "X2", "selector": {}, "app": { "linux": "x2" } },
                        { "id": "bad", "label": "B", "selector": { "globs": ["a["] }, "app": { "linux": "b" } }
                    ]),
                },
            ],
        );
        let o = openers_from(&snapshot);
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].label, "X2");
        // Unknown plugin: treated as community.
        assert_eq!(o[0].tier, Tier::Community);
    }
}
