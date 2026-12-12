//! `atomo.auth`: OAuth sign-in for plugins, and the brokered HTTPS client.
//!
//! A plugin declares the providers it signs in to under
//! `contributes["atomo.auth/providers"]`:
//!
//! ```json
//! { "id": "acme.drive.google", "title": "Google Drive",
//!   "authorizeUrl": "https://accounts.google.com/o/oauth2/v2/auth",
//!   "tokenUrl": "https://oauth2.googleapis.com/token",
//!   "scopes": ["https://www.googleapis.com/auth/drive.readonly"],
//!   "clientIdSetting": "acme.drive.clientId",
//!   "clientSecretSetting": "acme.drive.clientSecret",
//!   "extraAuthParams": { "access_type": "offline", "prompt": "consent" } }
//! ```
//!
//! Both URLs' hosts must be among the plugin's consented `net` hosts, and the
//! client credentials come from the plugin's own settings (the user brings
//! their OAuth client).
//!
//! - `auth.authorize {provider}` → `{account?}`: authorization code + PKCE
//!   (`S256`). The host opens the system browser on the provider's consent
//!   page with a loopback redirect (`http://127.0.0.1:<random port>/callback`),
//!   checks `state`, exchanges the code and keeps the tokens in the
//!   plugin's secret namespace (`atomo/<plugin>`, key `auth/<provider>`).
//!   Only from the shell's UI or while a command the user ran executes.
//! - `auth.status {provider}` → `{signedIn, account?}`.
//! - `auth.signOut {provider}`: revokes (with `revokeUrl`) and forgets.
//! - [`Auth::token`] (the WASM `atomo:host/auth` import): a fresh access
//!   token, refreshed shortly before it expires.
//!
//! [`http::HttpClient`] is the HTTPS client behind both the token calls and
//! the WASM `atomo:host/http` import: https only, every hop's host checked
//! against the plugin's `net` grants, manual redirects, size and time caps,
//! no cookies.

pub mod api;
pub mod http;
mod loopback;
mod pkce;
pub mod providers;
mod service;
mod tokens;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use atomo_kernel::{ActivationContext, KernelResult, NativePlugin};

pub use api::{AuthProviderParams, AuthStatus, AuthorizeResult};
pub use providers::{ProviderSpec, PROVIDERS_POINT};
pub use service::{Auth, AuthConfig, AuthError, Browser, SystemBrowser};

/// The `atomo.auth` native plugin; provides the [`Auth`] service.
#[derive(Default)]
pub struct AuthPlugin {
    config: AuthConfig,
}

impl AuthPlugin {
    pub fn new(config: AuthConfig) -> AuthPlugin {
        AuthPlugin { config }
    }
}

impl NativePlugin for AuthPlugin {
    fn manifest(&self) -> &'static str {
        include_str!("../atomo-plugin.json")
    }

    fn activate(&self, ctx: &mut ActivationContext<'_>) -> KernelResult<()> {
        let auth = Arc::new(Auth::new(
            ctx.kernel(),
            ctx.plugin_id(),
            self.config.clone(),
        ));
        ctx.provide(auth.clone());
        api::register(ctx, auth);
        Ok(())
    }
}
