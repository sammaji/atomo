//! `atomo.auth/providers` contributions: the OAuth providers a plugin signs
//! in to. A plugin only ever uses its own.

use std::collections::BTreeMap;

use atomo_kernel::{Kernel, KernelError, KernelResult};
use serde::Deserialize;
use serde_json::Value;

/// The extension point.
pub const PROVIDERS_POINT: &str = "atomo.auth/providers";

/// One provider, as contributed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSpec {
    pub id: String,
    pub title: String,
    pub authorize_url: String,
    pub token_url: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    /// The plugin's own setting holding the OAuth client ID.
    pub client_id_setting: String,
    /// The plugin's own setting holding the client secret, for providers
    /// that require one even with PKCE (desktop clients of some providers).
    #[serde(default)]
    pub client_secret_setting: Option<String>,
    /// Added to the authorization URL (`access_type=offline`…); never
    /// overrides the parameters the flow sets itself.
    #[serde(default)]
    pub extra_auth_params: BTreeMap<String, String>,
    /// RFC 7009 revocation endpoint, called on sign-out when present.
    #[serde(default)]
    pub revoke_url: Option<String>,
}

/// The provider `id` declared by `plugin`.
pub fn find(kernel: &Kernel, plugin: &str, id: &str) -> Option<ProviderSpec> {
    let registry = kernel.registry();
    registry
        .contributions(PROVIDERS_POINT)
        .iter()
        .filter(|c| c.plugin == plugin)
        .flat_map(|c| match &c.value {
            Value::Array(items) => items.clone(),
            v => vec![v.clone()],
        })
        .filter_map(|v| serde_json::from_value::<ProviderSpec>(v).ok())
        .find(|p| p.id == id)
}

/// A setting `plugin` declares itself, as a non-empty string.
pub fn own_setting(kernel: &Kernel, plugin: &str, key: &str) -> KernelResult<Option<String>> {
    let declared = kernel
        .registry()
        .settings
        .get(key)
        .is_some_and(|s| s.plugin == plugin);
    if !declared {
        return Err(KernelError::invalid_params(format!(
            "`{key}` is not a setting of {plugin}"
        )));
    }
    Ok(kernel
        .setting(key)
        .and_then(|v| v.as_str().map(str::trim).map(str::to_owned))
        .filter(|s| !s.is_empty()))
}
