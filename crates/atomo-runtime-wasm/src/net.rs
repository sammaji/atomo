//! The imports of networked worlds (`vfs-provider`): the plugin's own
//! settings, brokered HTTPS and OAuth tokens.
//!
//! Every HTTP request is checked against the plugin's consented `net` hosts
//! by [`HttpClient`] (each redirect hop too). Time spent waiting on the
//! network or a token refresh counts as host time, outside the guest's
//! deadline, but within the call's wall-clock backstop: a request never
//! waits past it.

use std::sync::Arc;
use std::time::Instant;

use atomo_auth::http::{HttpClient, HttpError, HttpRequest};
use atomo_auth::{Auth, AuthError};
use atomo_kernel::Kernel;

use crate::bindings::provider::atomo::host::{auth, http, settings};
use crate::store::StoreData;

/// What a networked plugin's imports act through.
pub struct NetHost {
    plugin: Arc<str>,
    kernel: Kernel,
    http: Arc<HttpClient>,
}

impl NetHost {
    pub fn new(plugin: &str, kernel: Kernel, http: Arc<HttpClient>) -> NetHost {
        NetHost {
            plugin: plugin.into(),
            kernel,
            http,
        }
    }

    /// A setting the plugin declares itself, as JSON text.
    fn setting(&self, key: &str) -> Option<String> {
        let own = self
            .kernel
            .registry()
            .settings
            .get(key)
            .is_some_and(|s| *s.plugin == *self.plugin);
        if !own {
            return None;
        }
        self.kernel
            .setting(key)
            .and_then(|v| serde_json::to_string(&v).ok())
    }

    fn token(&self, provider: &str) -> Result<String, AuthError> {
        let auth = self.kernel.service::<Auth>().ok_or_else(|| {
            AuthError::Failed("sign-in is unavailable (`atomo.auth` is not active)".into())
        })?;
        auth.token(&self.plugin, provider)
    }
}

impl settings::Host for StoreData {
    fn get(&mut self, key: String) -> Option<String> {
        self.net.as_ref()?.setting(&key)
    }
}

impl http::Host for StoreData {
    fn fetch(&mut self, req: http::Request) -> Result<http::Response, http::HttpError> {
        let Some(net) = self.net.clone() else {
            return Err(http::HttpError::Denied("no network for this plugin".into()));
        };
        self.call.http_requests += 1;
        if self.call.http_requests > self.quotas.max_http_requests_per_call {
            let msg = format!(
                "more than {} HTTP requests in one call",
                self.quotas.max_http_requests_per_call
            );
            self.quota_fault = Some(msg.clone());
            return Err(http::HttpError::Denied(msg));
        }
        let request = HttpRequest {
            method: req.method,
            url: req.url,
            headers: req.headers,
            body: req.body,
        };
        let started = Instant::now();
        let result = net
            .http
            .fetch(&net.plugin, request, Some(self.call.wall_deadline()));
        self.call.in_host += started.elapsed();
        let response = result.map_err(wit_error)?;
        self.call.http_bytes += response.body.len() as u64;
        if self.call.http_bytes > self.quotas.max_http_bytes_per_call {
            let msg = format!(
                "HTTP quota of {} MiB per call exceeded",
                self.quotas.max_http_bytes_per_call >> 20
            );
            self.quota_fault = Some(msg);
            return Err(http::HttpError::TooLarge);
        }
        Ok(http::Response {
            status: response.status,
            headers: response.headers,
            body: response.body,
        })
    }
}

fn wit_error(e: HttpError) -> http::HttpError {
    match e {
        HttpError::Denied(m) => http::HttpError::Denied(m),
        HttpError::InvalidRequest(m) => http::HttpError::InvalidRequest(m),
        HttpError::TooLarge => http::HttpError::TooLarge,
        HttpError::Timeout => http::HttpError::Timeout,
        HttpError::Network(m) => http::HttpError::Network(m),
    }
}

impl auth::Host for StoreData {
    fn token(&mut self, provider: String) -> Result<String, auth::AuthError> {
        let Some(net) = self.net.clone() else {
            return Err(auth::AuthError::Failed("no sign-in for this plugin".into()));
        };
        let started = Instant::now();
        let result = net.token(&provider);
        self.call.in_host += started.elapsed();
        result.map_err(|e| match e {
            AuthError::NotSignedIn => auth::AuthError::NotSignedIn,
            AuthError::UnknownProvider => auth::AuthError::UnknownProvider,
            AuthError::Failed(m) => auth::AuthError::Failed(m),
        })
    }
}
