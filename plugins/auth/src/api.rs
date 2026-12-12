//! The plugin API methods `auth.authorize`, `auth.status` and
//! `auth.signOut`. Each acts on the calling plugin's own providers.

use std::sync::Arc;

use atomo_kernel::{ActivationContext, CallContext, Caller, Kernel, KernelError, KernelResult};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::service::Auth;

/// `auth.authorize`, `auth.status` and `auth.signOut` params.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuthProviderParams {
    /// An ID from the plugin's `atomo.auth/providers` contribution.
    pub provider: String,
    /// The plugin acting, when the shell calls for an in-realm frontend or
    /// from its own UI (ignored for sandboxed callers, whose identity the
    /// bridge sets).
    #[serde(default)]
    #[ts(optional)]
    pub plugin: Option<String>,
}

/// `auth.authorize` → the account that signed in, when the provider says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuthorizeResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account: Option<String>,
}

/// `auth.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuthStatus {
    pub signed_in: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account: Option<String>,
}

/// The plugin a call acts for.
fn acting_plugin(call: &CallContext, claimed: Option<String>) -> KernelResult<String> {
    match (&call.caller, claimed) {
        (Caller::Plugin(id), _) => Ok(id.clone()),
        (_, Some(id)) => Ok(id),
        (_, None) => Err(KernelError::invalid_params("missing `plugin`")),
    }
}

/// Signing in opens the browser, so it must come from the user: the shell's
/// own UI, or a plugin while a command the user ran is executing.
fn require_user(kernel: &Kernel, call: &CallContext, plugin: &str) -> KernelResult<()> {
    match &call.caller {
        Caller::Shell => Ok(()),
        Caller::Plugin(_) if kernel.broker().in_user_invocation(plugin) => Ok(()),
        _ => Err(KernelError::forbidden(format!(
            "{plugin} may sign in only from a command the user runs"
        ))),
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> KernelResult<T> + Send + 'static,
) -> KernelResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|e| Err(KernelError::internal(format!("auth task failed: {e}"))))
}

pub(crate) fn register(ctx: &mut ActivationContext<'_>, auth: Arc<Auth>) {
    let (a, kernel) = (auth.clone(), ctx.kernel());
    ctx.api("auth.authorize", move |call, p: AuthProviderParams| {
        let (auth, kernel) = (a.clone(), kernel.clone());
        async move {
            let plugin = acting_plugin(&call, p.plugin)?;
            require_user(&kernel, &call, &plugin)?;
            blocking(move || auth.authorize(&plugin, &p.provider)).await
        }
    });

    let a = auth.clone();
    ctx.api("auth.status", move |call, p: AuthProviderParams| {
        let auth = a.clone();
        async move {
            let plugin = acting_plugin(&call, p.plugin)?;
            blocking(move || auth.status(&plugin, &p.provider)).await
        }
    });

    ctx.api("auth.signOut", move |call, p: AuthProviderParams| {
        let auth = auth.clone();
        async move {
            let plugin = acting_plugin(&call, p.plugin)?;
            blocking(move || auth.sign_out(&plugin, &p.provider)).await
        }
    });
}
