//! The brokered HTTPS client: every request a plugin makes through the host
//! (a WASM provider's `atomo:host/http`, the OAuth token endpoint calls made
//! for it) goes through [`HttpClient::fetch`], which checks the URL's host
//! against the plugin's `net` grants on every hop.
//!
//! Blocking by design: it runs on the blocking thread of a WASM host call or
//! inside `spawn_blocking`, never on the async runtime.

use std::time::{Duration, Instant};

use atomo_kernel::{Broker, Decision, Principal};
use url::Url;

/// Size and time limits of one [`HttpClient::fetch`].
#[derive(Debug, Clone)]
pub struct HttpLimits {
    /// Total time for one request, redirects included.
    pub timeout: Duration,
    pub max_request_body: usize,
    pub max_response_body: usize,
    pub max_redirects: u32,
}

impl Default for HttpLimits {
    fn default() -> Self {
        HttpLimits {
            timeout: Duration::from_secs(30),
            max_request_body: 32 << 20,
            max_response_body: 32 << 20,
            max_redirects: 5,
        }
    }
}

/// How an [`HttpClient`] is built.
#[derive(Debug, Clone, Default)]
pub struct HttpOptions {
    pub limits: HttpLimits,
    /// Also allow plain `http://127.0.0.1` (local test servers). Tests only.
    #[cfg(feature = "test-loopback")]
    pub allow_loopback_http: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

impl HttpRequest {
    pub fn new(method: &str, url: &str) -> HttpRequest {
        HttpRequest {
            method: method.to_owned(),
            url: url.to_owned(),
            headers: Vec::new(),
            body: None,
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> HttpRequest {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    /// A form-encoded `POST` body.
    pub fn form(self, fields: &[(&str, &str)]) -> HttpRequest {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish();
        HttpRequest {
            body: Some(body.into_bytes()),
            ..self.header("content-type", "application/x-www-form-urlencoded")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    /// Lowercase names, in arrival order.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HttpError {
    #[error("denied: {0}")]
    Denied(String),
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("the request or response is too large")]
    TooLarge,
    #[error("timed out")]
    Timeout,
    #[error("network error: {0}")]
    Network(String),
}

const METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"];

/// Headers the client owns: framing, hop-by-hop, routing.
const RESERVED_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "upgrade",
    "te",
    "trailer",
    "expect",
    "proxy-authorization",
    "proxy-connection",
];

/// The brokered client. Cheap to share (`Arc`); keeps a connection pool and
/// no cookies.
pub struct HttpClient {
    broker: Broker,
    agent: ureq::Agent,
    options: HttpOptions,
}

impl HttpClient {
    pub fn new(broker: Broker, options: HttpOptions) -> HttpClient {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .user_agent("Atomo")
            .timeout_connect(Some(Duration::from_secs(15)))
            .max_response_header_size(64 << 10)
            .build();
        HttpClient {
            broker,
            agent: ureq::Agent::new_with_config(config),
            options,
        }
    }

    pub fn limits(&self) -> &HttpLimits {
        &self.options.limits
    }

    fn allows_loopback_http(&self) -> bool {
        #[cfg(feature = "test-loopback")]
        {
            self.options.allow_loopback_http
        }
        #[cfg(not(feature = "test-loopback"))]
        {
            false
        }
    }

    /// May `plugin` reach `url`? Checks the scheme and asks the broker about
    /// the host (audited). Returns the parsed URL.
    pub fn check(&self, plugin: &str, url: &str) -> Result<Url, HttpError> {
        let parsed =
            Url::parse(url).map_err(|e| HttpError::InvalidRequest(format!("`{url}`: {e}")))?;
        let host = parsed
            .host_str()
            .filter(|h| !h.is_empty())
            .ok_or_else(|| HttpError::InvalidRequest(format!("`{url}` names no host")))?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(HttpError::InvalidRequest(
                "credentials in URLs are not allowed".into(),
            ));
        }
        let loopback =
            parsed.scheme() == "http" && host == "127.0.0.1" && self.allows_loopback_http();
        if parsed.scheme() != "https" && !loopback {
            return Err(HttpError::Denied(format!("`{url}` is not https")));
        }
        let resource = match parsed.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
        let principal = Principal::Plugin(plugin.to_owned());
        match self.broker.check(&principal, "net", &resource) {
            Decision::Allow => Ok(parsed),
            Decision::Deny(why) => Err(HttpError::Denied(why)),
            Decision::Prompt => Err(HttpError::Denied(format!(
                "{plugin} may not reach {resource} without the user's consent"
            ))),
        }
    }

    /// Send `req` for `plugin`, following redirects (each hop re-checked).
    /// `deadline` caps the total time further (a WASM call's wall clock).
    pub fn fetch(
        &self,
        plugin: &str,
        req: HttpRequest,
        deadline: Option<Instant>,
    ) -> Result<HttpResponse, HttpError> {
        let limits = &self.options.limits;
        let mut method = req.method.to_ascii_uppercase();
        if !METHODS.contains(&method.as_str()) {
            return Err(HttpError::InvalidRequest(format!(
                "method `{}` is not supported",
                req.method
            )));
        }
        let mut headers = validate_headers(req.headers)?;
        let mut body = req.body;
        if body
            .as_ref()
            .is_some_and(|b| b.len() > limits.max_request_body)
        {
            return Err(HttpError::TooLarge);
        }
        let deadline = {
            let own = Instant::now() + limits.timeout;
            deadline.map_or(own, |d| d.min(own))
        };
        let mut url = self.check(plugin, &req.url)?;
        for _ in 0..=limits.max_redirects {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(HttpError::Timeout);
            }
            let response = self.send(&method, &url, &headers, body.as_deref(), remaining)?;
            let status = response.status().as_u16();
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            match (status, location) {
                (301 | 302 | 303 | 307 | 308, Some(location)) => {
                    let next = url.join(&location).map_err(|e| {
                        HttpError::Network(format!("bad redirect to `{location}`: {e}"))
                    })?;
                    let next = self.check(plugin, next.as_str())?;
                    if status == 303 || (matches!(status, 301 | 302) && method == "POST") {
                        method = "GET".into();
                        body = None;
                        headers.retain(|(n, _)| !n.starts_with("content-"));
                    }
                    // Credentials meant for one host never travel to another.
                    if next.host_str() != url.host_str() || next.port() != url.port() {
                        headers.retain(|(n, _)| n != "authorization");
                    }
                    url = next;
                }
                _ => return self.read(response),
            }
        }
        Err(HttpError::Network(format!(
            "more than {} redirects",
            limits.max_redirects
        )))
    }

    fn send(
        &self,
        method: &str,
        url: &Url,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<ureq::http::Response<ureq::Body>, HttpError> {
        let mut builder = ureq::http::Request::builder()
            .method(method)
            .uri(url.as_str());
        for (name, value) in headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        let invalid = |e: ureq::http::Error| HttpError::InvalidRequest(e.to_string());
        let result = match body {
            Some(body) => {
                let req = builder.body(body.to_vec()).map_err(invalid)?;
                let req = self
                    .agent
                    .configure_request(req)
                    .timeout_global(Some(timeout))
                    .build();
                self.agent.run(req)
            }
            None => {
                let req = builder.body(()).map_err(invalid)?;
                let req = self
                    .agent
                    .configure_request(req)
                    .timeout_global(Some(timeout))
                    .build();
                self.agent.run(req)
            }
        };
        result.map_err(network_error)
    }

    fn read(
        &self,
        mut response: ureq::http::Response<ureq::Body>,
    ) -> Result<HttpResponse, HttpError> {
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .map(|(n, v)| {
                (
                    n.as_str().to_ascii_lowercase(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect();
        let body = response
            .body_mut()
            .with_config()
            .limit(self.options.limits.max_response_body as u64)
            .read_to_vec()
            .map_err(network_error)?;
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

/// Lowercase the names and refuse reserved or malformed headers.
fn validate_headers(headers: Vec<(String, String)>) -> Result<Vec<(String, String)>, HttpError> {
    headers
        .into_iter()
        .map(|(name, value)| {
            let name = name.to_ascii_lowercase();
            let token = !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
            if !token || value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
                return Err(HttpError::InvalidRequest(format!("bad header `{name}`")));
            }
            if RESERVED_HEADERS.contains(&name.as_str()) {
                return Err(HttpError::InvalidRequest(format!(
                    "the `{name}` header is set by the host"
                )));
            }
            Ok((name, value))
        })
        .collect()
}

fn network_error(e: ureq::Error) -> HttpError {
    match e {
        ureq::Error::Timeout(_) => HttpError::Timeout,
        ureq::Error::BodyExceedsLimit(_) => HttpError::TooLarge,
        ureq::Error::Http(e) => HttpError::InvalidRequest(e.to_string()),
        ureq::Error::BadUri(u) => HttpError::InvalidRequest(format!("bad URL `{u}`")),
        ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::TimedOut => HttpError::Timeout,
        other => HttpError::Network(other.to_string()),
    }
}
