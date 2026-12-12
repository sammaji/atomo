//! The [`Auth`] service: signing in (authorization code + PKCE through the
//! system browser and a loopback redirect), status, sign-out, and fresh
//! access tokens for a plugin's backend.
//!
//! Tokens live in the plugin's own secret namespace under `auth/<provider>`
//! (keychain service `atomo/<plugin>`). The plugin never reads them there:
//! its backend gets access tokens through [`Auth::token`], refreshed here.
//! Every blocking method runs network I/O: call it from a blocking thread.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use atomo_kernel::{ErrorCode, Kernel, KernelError, KernelResult, Principal, SecretStore};
use parking_lot::Mutex;
use serde_json::json;
use url::Url;

use crate::api::{AuthStatus, AuthorizeResult};
use crate::http::{HttpClient, HttpError, HttpOptions};
use crate::loopback::{Callback, Loopback};
use crate::pkce::Pkce;
use crate::providers::{self, ProviderSpec};
use crate::tokens::{self, now_ms, Endpoint, EndpointError, TokenSet};

/// Opens the authorization page for the user.
pub trait Browser: Send + Sync + 'static {
    fn open(&self, url: &str) -> std::io::Result<()>;
}

/// The system's default browser, through the OS launcher (no shell).
pub struct SystemBrowser;

impl Browser for SystemBrowser {
    fn open(&self, url: &str) -> std::io::Result<()> {
        open::that_detached(url)
    }
}

/// How the plugin is set up; tests swap the browser and shorten the wait.
#[derive(Clone)]
pub struct AuthConfig {
    pub http: HttpOptions,
    pub browser: Arc<dyn Browser>,
    /// How long a sign-in waits for the browser to come back.
    pub sign_in_timeout: Duration,
}

impl Default for AuthConfig {
    fn default() -> Self {
        AuthConfig {
            http: HttpOptions::default(),
            browser: Arc::new(SystemBrowser),
            sign_in_timeout: Duration::from_secs(300),
        }
    }
}

/// Why no access token could be handed out.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("not signed in")]
    NotSignedIn,
    #[error("no such sign-in provider")]
    UnknownProvider,
    #[error("{0}")]
    Failed(String),
}

/// Authorization request parameters the flow sets itself.
const RESERVED_PARAMS: &[&str] = &[
    "response_type",
    "client_id",
    "redirect_uri",
    "scope",
    "state",
    "code_challenge",
    "code_challenge_method",
];

type Key = (String, String);

pub struct Auth {
    kernel: Kernel,
    me: Principal,
    http: Arc<HttpClient>,
    browser: Arc<dyn Browser>,
    sign_in_timeout: Duration,
    /// Sign-ins in progress, one per plugin and provider.
    signing_in: Mutex<HashSet<Key>>,
    /// One refresh at a time per plugin and provider (concurrent guest calls
    /// would otherwise race to rotate the refresh token).
    refreshing: Mutex<HashMap<Key, Arc<Mutex<()>>>>,
}

impl Auth {
    pub fn new(kernel: Kernel, me: &str, config: AuthConfig) -> Auth {
        let http = Arc::new(HttpClient::new(kernel.broker().clone(), config.http));
        Auth {
            kernel,
            me: Principal::Plugin(me.to_owned()),
            http,
            browser: config.browser,
            sign_in_timeout: config.sign_in_timeout,
            signing_in: Mutex::new(HashSet::new()),
            refreshing: Mutex::new(HashMap::new()),
        }
    }

    /// The brokered HTTP client the token calls use.
    pub fn http(&self) -> &Arc<HttpClient> {
        &self.http
    }

    fn spec(&self, plugin: &str, provider: &str) -> KernelResult<ProviderSpec> {
        providers::find(&self.kernel, plugin, provider).ok_or_else(|| {
            KernelError::not_found(format!(
                "{plugin} declares no `{provider}` in {}",
                providers::PROVIDERS_POINT
            ))
        })
    }

    /// A fresh access token, refreshed when it is about to expire.
    pub fn token(&self, plugin: &str, provider: &str) -> Result<String, AuthError> {
        let spec =
            providers::find(&self.kernel, plugin, provider).ok_or(AuthError::UnknownProvider)?;
        let lock = self
            .refreshing
            .lock()
            .entry((plugin.to_owned(), provider.to_owned()))
            .or_default()
            .clone();
        let _one_at_a_time = lock.lock();
        let failed = |e: KernelError| AuthError::Failed(e.message);
        let tokens = self
            .load(plugin, provider)
            .map_err(failed)?
            .filter(|t| t.scopes == spec.scopes)
            .ok_or(AuthError::NotSignedIn)?;
        if tokens.access_valid(now_ms()) {
            return Ok(tokens.access_token);
        }
        if tokens.refresh_token.is_none() {
            return Err(AuthError::NotSignedIn);
        }
        let (client_id, client_secret) = self.client(plugin, &spec).map_err(failed)?;
        let endpoint = Endpoint {
            http: &self.http,
            plugin,
            token_url: &spec.token_url,
            client_id: &client_id,
            client_secret: client_secret.as_deref(),
        };
        match endpoint.refresh(&tokens) {
            Ok(fresh) => {
                self.save(plugin, provider, &fresh).map_err(failed)?;
                Ok(fresh.access_token)
            }
            Err(EndpointError::InvalidGrant(_)) => {
                self.forget(plugin, provider).map_err(failed)?;
                Err(AuthError::NotSignedIn)
            }
            Err(EndpointError::Failed(m)) => Err(AuthError::Failed(m)),
        }
    }

    /// Run the whole sign-in: open the browser on the provider's consent
    /// page and wait for it to redirect back with a code. The caller has
    /// already established that the user asked for this.
    pub fn authorize(&self, plugin: &str, provider: &str) -> KernelResult<AuthorizeResult> {
        let spec = self.spec(plugin, provider)?;
        let (client_id, client_secret) = self.client(plugin, &spec)?;
        let denied = |e: HttpError| KernelError::forbidden(e.to_string());
        let mut authorize_url = self
            .http
            .check(plugin, &spec.authorize_url)
            .map_err(denied)?;
        self.http.check(plugin, &spec.token_url).map_err(denied)?;

        let key = (plugin.to_owned(), provider.to_owned());
        if !self.signing_in.lock().insert(key.clone()) {
            return Err(KernelError::new(
                ErrorCode::Conflict,
                format!("signing in to {} is already in progress", spec.title),
            ));
        }
        let result = self.sign_in(
            plugin,
            &spec,
            &client_id,
            client_secret.as_deref(),
            &mut authorize_url,
        );
        self.signing_in.lock().remove(&key);
        let tokens = result?;
        self.save(plugin, provider, &tokens)?;
        Ok(AuthorizeResult {
            account: tokens.account,
        })
    }

    fn sign_in(
        &self,
        plugin: &str,
        spec: &ProviderSpec,
        client_id: &str,
        client_secret: Option<&str>,
        authorize_url: &mut Url,
    ) -> KernelResult<TokenSet> {
        let io = |e: std::io::Error| KernelError::io(e.to_string());
        let pkce = Pkce::new().map_err(io)?;
        let loopback = Loopback::bind().map_err(io)?;
        let redirect_uri = loopback.redirect_uri();
        {
            let mut query = authorize_url.query_pairs_mut();
            query
                .append_pair("response_type", "code")
                .append_pair("client_id", client_id)
                .append_pair("redirect_uri", &redirect_uri)
                .append_pair("state", &pkce.state)
                .append_pair("code_challenge", &pkce.challenge)
                .append_pair("code_challenge_method", "S256");
            if !spec.scopes.is_empty() {
                query.append_pair("scope", &spec.scopes.join(" "));
            }
            for (k, v) in &spec.extra_auth_params {
                if !RESERVED_PARAMS.contains(&k.as_str()) {
                    query.append_pair(k, v);
                }
            }
        }
        self.browser.open(authorize_url.as_str()).map_err(|e| {
            KernelError::new(
                ErrorCode::Unavailable,
                format!("cannot open the browser to sign in: {e}"),
            )
        })?;
        let deadline = Instant::now() + self.sign_in_timeout;
        let unauthorized = |m: String| KernelError::new(ErrorCode::Unauthorized, m);
        let code = match loopback
            .wait(&pkce.state, &spec.title, deadline)
            .map_err(unauthorized)?
        {
            Callback::Code(code) => code,
            Callback::Refused(why) => {
                return Err(unauthorized(format!(
                    "signing in to {} was not completed: {why}",
                    spec.title
                )))
            }
        };
        Endpoint {
            http: &self.http,
            plugin,
            token_url: &spec.token_url,
            client_id,
            client_secret,
        }
        .exchange(&code, &redirect_uri, &pkce.verifier, &spec.scopes)
        .map_err(|e| unauthorized(format!("signing in to {} failed: {e}", spec.title)))
    }

    pub fn status(&self, plugin: &str, provider: &str) -> KernelResult<AuthStatus> {
        let spec = self.spec(plugin, provider)?;
        let tokens = self
            .load(plugin, provider)?
            .filter(|t| t.scopes == spec.scopes && t.usable(now_ms()));
        Ok(AuthStatus {
            signed_in: tokens.is_some(),
            account: tokens.and_then(|t| t.account),
        })
    }

    /// Forget the tokens; revoke them first when the provider says how.
    pub fn sign_out(&self, plugin: &str, provider: &str) -> KernelResult<()> {
        let spec = self.spec(plugin, provider)?;
        if let (Some(url), Some(tokens)) = (&spec.revoke_url, self.load(plugin, provider)?) {
            let token = tokens.refresh_token.unwrap_or(tokens.access_token);
            // A failed revocation must not keep the user signed in here.
            let _ = tokens::revoke(&self.http, plugin, url, &token);
        }
        self.forget(plugin, provider)
    }

    /// The client ID (required) and secret from the plugin's own settings.
    fn client(&self, plugin: &str, spec: &ProviderSpec) -> KernelResult<(String, Option<String>)> {
        let id = providers::own_setting(&self.kernel, plugin, &spec.client_id_setting)?
            .ok_or_else(|| {
                KernelError::new(
                    ErrorCode::InvalidSettings,
                    format!(
                        "set the {} client ID (`{}`) in the plugin's settings first",
                        spec.title, spec.client_id_setting
                    ),
                )
                .with_data(json!({ "errors": { &spec.client_id_setting: "required" } }))
            })?;
        let secret = match &spec.client_secret_setting {
            Some(key) => providers::own_setting(&self.kernel, plugin, key)?,
            None => None,
        };
        Ok((id, secret))
    }

    fn store(&self, plugin: &str) -> KernelResult<(String, Arc<dyn SecretStore>)> {
        self.kernel.broker().secrets_on_behalf(&self.me, plugin)
    }

    fn load(&self, plugin: &str, provider: &str) -> KernelResult<Option<TokenSet>> {
        let (service, store) = self.store(plugin)?;
        // An unreadable record is as good as none: the user signs in again.
        Ok(store
            .get(&service, &secret_key(provider))?
            .and_then(|text| serde_json::from_str(&text).ok()))
    }

    fn save(&self, plugin: &str, provider: &str, tokens: &TokenSet) -> KernelResult<()> {
        let (service, store) = self.store(plugin)?;
        let text =
            serde_json::to_string(tokens).map_err(|e| KernelError::internal(e.to_string()))?;
        store.set(&service, &secret_key(provider), &text)
    }

    fn forget(&self, plugin: &str, provider: &str) -> KernelResult<()> {
        let (service, store) = self.store(plugin)?;
        store.delete(&service, &secret_key(provider))
    }
}

fn secret_key(provider: &str) -> String {
    format!("auth/{provider}")
}
