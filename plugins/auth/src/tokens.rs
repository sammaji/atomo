//! Tokens: what is kept in the plugin's secret namespace, and the token
//! endpoint calls (code exchange, refresh, revocation).

use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::http::{HttpClient, HttpError, HttpRequest};

/// Access tokens this close to expiry are refreshed before use.
pub const EXPIRY_MARGIN_MS: i64 = 60_000;

/// A signed-in provider, as stored (JSON) under `auth/<provider>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenSet {
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Unix epoch milliseconds; `None` = no stated expiry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
    /// Who signed in (the ID token's email or name), for display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The scopes asked for: a manifest asking for others needs a new sign-in.
    #[serde(default)]
    pub scopes: Vec<String>,
}

impl TokenSet {
    pub fn access_valid(&self, now_ms: i64) -> bool {
        self.expires_at_ms
            .is_none_or(|at| at - EXPIRY_MARGIN_MS > now_ms)
    }

    /// Usable now or after a refresh.
    pub fn usable(&self, now_ms: i64) -> bool {
        self.refresh_token.is_some() || self.access_valid(now_ms)
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// A token endpoint's success response (RFC 6749, section 5.1).
#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    id_token: Option<String>,
}

/// A token endpoint's error response (RFC 6749, section 5.2).
#[derive(Debug, Deserialize)]
struct ErrorResponse {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndpointError {
    /// The grant is no longer valid (`invalid_grant`): sign in again.
    InvalidGrant(String),
    Failed(String),
}

impl std::fmt::Display for EndpointError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EndpointError::InvalidGrant(m) | EndpointError::Failed(m) => f.write_str(m),
        }
    }
}

/// Client credentials and the endpoint, for one call.
pub struct Endpoint<'a> {
    pub http: &'a HttpClient,
    pub plugin: &'a str,
    pub token_url: &'a str,
    pub client_id: &'a str,
    pub client_secret: Option<&'a str>,
}

impl Endpoint<'_> {
    /// Exchange an authorization code (with its PKCE verifier).
    pub fn exchange(
        &self,
        code: &str,
        redirect_uri: &str,
        verifier: &str,
        scopes: &[String],
    ) -> Result<TokenSet, EndpointError> {
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier),
        ];
        self.credentials(&mut form);
        let r = self.post(&form)?;
        Ok(TokenSet {
            account: r.id_token.as_deref().and_then(account_of),
            access_token: r.access_token,
            refresh_token: r.refresh_token,
            expires_at_ms: r.expires_in.map(|s| now_ms() + s * 1000),
            scopes: scopes.to_vec(),
        })
    }

    /// Refresh `old`; providers may rotate the refresh token.
    pub fn refresh(&self, old: &TokenSet) -> Result<TokenSet, EndpointError> {
        let refresh = old
            .refresh_token
            .as_deref()
            .ok_or_else(|| EndpointError::InvalidGrant("no refresh token".into()))?;
        let mut form = vec![("grant_type", "refresh_token"), ("refresh_token", refresh)];
        self.credentials(&mut form);
        let r = self.post(&form)?;
        Ok(TokenSet {
            account: r
                .id_token
                .as_deref()
                .and_then(account_of)
                .or_else(|| old.account.clone()),
            access_token: r.access_token,
            refresh_token: r.refresh_token.or_else(|| old.refresh_token.clone()),
            expires_at_ms: r.expires_in.map(|s| now_ms() + s * 1000),
            scopes: old.scopes.clone(),
        })
    }

    fn credentials<'a>(&'a self, form: &mut Vec<(&'a str, &'a str)>) {
        form.push(("client_id", self.client_id));
        if let Some(secret) = self.client_secret {
            form.push(("client_secret", secret));
        }
    }

    fn post(&self, form: &[(&str, &str)]) -> Result<TokenResponse, EndpointError> {
        let req = HttpRequest::new("POST", self.token_url)
            .header("accept", "application/json")
            .form(form);
        let res = self
            .http
            .fetch(self.plugin, req, None)
            .map_err(|e| EndpointError::Failed(format!("token endpoint: {e}")))?;
        if (200..300).contains(&res.status) {
            return serde_json::from_slice(&res.body).map_err(|e| {
                EndpointError::Failed(format!("token endpoint: unexpected response ({e})"))
            });
        }
        match serde_json::from_slice::<ErrorResponse>(&res.body) {
            Ok(e) => {
                let message = match e.error_description {
                    Some(d) => format!("{}: {d}", e.error),
                    None => e.error.clone(),
                };
                if e.error == "invalid_grant" {
                    Err(EndpointError::InvalidGrant(message))
                } else {
                    Err(EndpointError::Failed(message))
                }
            }
            Err(_) => Err(EndpointError::Failed(format!(
                "token endpoint: HTTP {}",
                res.status
            ))),
        }
    }
}

/// Ask the provider to forget `token` (RFC 7009). Best effort.
pub fn revoke(http: &HttpClient, plugin: &str, url: &str, token: &str) -> Result<(), HttpError> {
    let req = HttpRequest::new("POST", url).form(&[("token", token)]);
    http.fetch(plugin, req, None).map(|_| ())
}

/// The display name in an ID token's claims (`email`, else `name`). The
/// token came straight from the token endpoint over TLS and is only shown,
/// so its signature is not checked.
fn account_of(id_token: &str) -> Option<String> {
    let payload = id_token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    ["email", "name", "preferred_username"]
        .iter()
        .find_map(|k| claims.get(k)?.as_str().map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_and_accounts() {
        let t = TokenSet {
            access_token: "a".into(),
            refresh_token: None,
            expires_at_ms: Some(100_000),
            account: None,
            scopes: vec![],
        };
        assert!(t.access_valid(30_000));
        assert!(!t.access_valid(50_000));
        assert!(!t.usable(50_000));
        let claims = URL_SAFE_NO_PAD.encode(br#"{"email":"me@example.com","sub":"1"}"#);
        assert_eq!(
            account_of(&format!("h.{claims}.sig")).as_deref(),
            Some("me@example.com")
        );
        assert_eq!(account_of("garbage"), None);
    }
}
