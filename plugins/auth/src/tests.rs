//! The sign-in flow and the brokered client against a local mock OAuth
//! server (plain `http://127.0.0.1`, allowed by the `test-loopback` feature
//! only), through a real kernel.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use atomo_kernel::broker::MemorySecrets;
use atomo_kernel::{CallContext, Caller, Kernel, KernelConfig, SecretStore, Tier};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use parking_lot::Mutex;
use serde_json::{json, Value};
use url::Url;

use super::*;
use crate::http::{HttpClient, HttpError, HttpLimits, HttpOptions, HttpRequest};

/// One request as the mock server saw it.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: String,
}

impl Seen {
    fn form(&self) -> HashMap<String, String> {
        url::form_urlencoded::parse(self.body.as_bytes())
            .into_owned()
            .collect()
    }
}

type Handler = dyn Fn(&Seen) -> (u16, Vec<(String, String)>, Vec<u8>) + Send + Sync;

/// A one-request-per-connection HTTP/1.1 server on a random loopback port.
struct Mock {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Mock {
    fn start(
        handler: impl Fn(&Seen) -> (u16, Vec<(String, String)>, Vec<u8>) + Send + Sync + 'static,
    ) -> Mock {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let handler: Arc<Handler> = Arc::new(handler);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (log, handler) = (log.clone(), handler.clone());
                std::thread::spawn(move || serve(stream, &log, &*handler));
            }
        });
        Mock { port, seen }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn requests(&self, path: &str) -> Vec<Seen> {
        self.seen
            .lock()
            .iter()
            .filter(|s| s.path.split('?').next() == Some(path))
            .cloned()
            .collect()
    }
}

fn serve(stream: TcpStream, log: &Mutex<Vec<Seen>>, handler: &Handler) {
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut parts = line.split_whitespace();
    let (method, path) = (
        parts.next().unwrap_or("").to_owned(),
        parts.next().unwrap_or("").to_owned(),
    );
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).is_err() || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    let len: usize = headers
        .get("content-length")
        .and_then(|l| l.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; len];
    let _ = reader.read_exact(&mut body);
    let seen = Seen {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    };
    log.lock().push(seen.clone());
    let (status, extra, body) = handler(&seen);
    let mut out = &stream;
    let _ = write!(
        out,
        "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n",
        body.len()
    );
    for (k, v) in extra {
        let _ = write!(out, "{k}: {v}\r\n");
    }
    let _ = out.write_all(b"\r\n");
    let _ = out.write_all(&body);
}

fn json_response(status: u16, v: Value) -> (u16, Vec<(String, String)>, Vec<u8>) {
    (
        status,
        vec![("content-type".into(), "application/json".into())],
        v.to_string().into_bytes(),
    )
}

/// The provider side: issues `code-1` for the PKCE challenge it was shown,
/// then access tokens that expire within the refresh margin.
struct Provider {
    mock: Mock,
    challenge: Arc<Mutex<Option<String>>>,
}

impl Provider {
    fn start() -> Provider {
        let challenge: Arc<Mutex<Option<String>>> = Default::default();
        let expected = challenge.clone();
        let refreshes = Arc::new(Mutex::new(0u32));
        let mock = Mock::start(move |req| {
            let form = req.form();
            match (req.method.as_str(), req.path.as_str()) {
                ("POST", "/token")
                    if form.get("grant_type").map(String::as_str) == Some("authorization_code") =>
                {
                    let verifier = form.get("code_verifier").cloned().unwrap_or_default();
                    let ok = form.get("code").map(String::as_str) == Some("code-1")
                        && form.get("client_id").map(String::as_str) == Some("client-1")
                        && expected.lock().as_deref()
                            == Some(crate::pkce::challenge(&verifier).as_str());
                    if !ok {
                        return json_response(400, json!({ "error": "invalid_grant" }));
                    }
                    let claims = URL_SAFE_NO_PAD.encode(br#"{"email":"me@example.com"}"#);
                    json_response(
                        200,
                        json!({
                            "access_token": "at-1", "refresh_token": "rt-1", "expires_in": 30,
                            "token_type": "Bearer", "id_token": format!("h.{claims}.s"),
                        }),
                    )
                }
                ("POST", "/token") => {
                    if form.get("refresh_token").map(String::as_str) != Some("rt-1") {
                        return json_response(
                            400,
                            json!({ "error": "invalid_grant", "error_description": "revoked" }),
                        );
                    }
                    let mut n = refreshes.lock();
                    *n += 1;
                    json_response(
                        200,
                        json!({ "access_token": format!("at-r{n}"), "expires_in": 3600 }),
                    )
                }
                ("POST", "/revoke") => (200, vec![], vec![]),
                _ => (404, vec![], vec![]),
            }
        });
        Provider { mock, challenge }
    }
}

/// Plays the user: approves in the "browser" by following the redirect.
struct FakeBrowser {
    challenge: Arc<Mutex<Option<String>>>,
    opened: Mutex<Vec<String>>,
    /// Replace the returned `state` (an attacker's callback).
    forge_state: bool,
}

impl Browser for FakeBrowser {
    fn open(&self, url: &str) -> std::io::Result<()> {
        self.opened.lock().push(url.to_owned());
        let url = Url::parse(url).unwrap();
        let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
        *self.challenge.lock() = q.get("code_challenge").cloned();
        let state = if self.forge_state {
            "forged".into()
        } else {
            q["state"].clone()
        };
        let callback = format!("{}?code=code-1&state={state}", q["redirect_uri"]);
        std::thread::spawn(move || {
            let url = Url::parse(&callback).unwrap();
            let mut s = TcpStream::connect((url.host_str().unwrap(), url.port().unwrap())).unwrap();
            let target = format!("{}?{}", url.path(), url.query().unwrap());
            write!(s, "GET {target} HTTP/1.1\r\nhost: x\r\n\r\n").unwrap();
            let mut page = String::new();
            let _ = s.read_to_string(&mut page);
        });
        Ok(())
    }
}

fn loopback_options() -> HttpOptions {
    HttpOptions {
        allow_loopback_http: true,
        ..Default::default()
    }
}

fn drive_manifest(id: &str, base: &str, hosts: &[&str], client_id: &str) -> &'static str {
    let m = json!({
        "manifestVersion": 1, "id": id, "version": "1.0.0", "displayName": "Drive",
        "description": "", "engines": { "atomo": "^0.1.0" },
        "frontend": { "runtime": "sandbox" },
        "dependencies": { "atomo.auth": "^0.1.0" },
        "permissions": { "required": [{ "id": "net", "hosts": hosts, "reason": "sync" }] },
        "contributes": {
            "commands": [{ "id": format!("{id}.signIn"), "title": "Sign in" }],
            "settings": {
                format!("{id}.clientId"): { "type": "string", "default": client_id, "description": "OAuth client" }
            },
            "atomo.auth/providers": [{
                "id": "google", "title": "Google Drive",
                "authorizeUrl": format!("{base}/authorize"), "tokenUrl": format!("{base}/token"),
                "revokeUrl": format!("{base}/revoke"),
                "scopes": ["drive.readonly"], "clientIdSetting": format!("{id}.clientId"),
                "extraAuthParams": { "access_type": "offline", "state": "overridden?" }
            }]
        }
    });
    Box::leak(m.to_string().into_boxed_str())
}

struct Env {
    kernel: Kernel,
    provider: Provider,
    browser: Arc<FakeBrowser>,
    secrets: Arc<MemorySecrets>,
}

fn env(forge_state: bool) -> Env {
    let provider = Provider::start();
    let browser = Arc::new(FakeBrowser {
        challenge: provider.challenge.clone(),
        opened: Mutex::new(Vec::new()),
        forge_state,
    });
    let secrets = Arc::new(MemorySecrets::default());
    let base = provider.mock.url("");
    let kernel = Kernel::builder(tokio::runtime::Handle::current())
        .config(KernelConfig::default())
        .secret_store(secrets.clone())
        .native(AuthPlugin::new(AuthConfig {
            http: loopback_options(),
            browser: browser.clone(),
            sign_in_timeout: Duration::from_secs(10),
        }))
        .manifest(
            drive_manifest("acme.drive", &base, &["127.0.0.1"], "client-1"),
            Tier::Dev,
        )
        .manifest(
            drive_manifest("acme.nonet", &base, &["example.com"], "client-1"),
            Tier::Dev,
        )
        .manifest(
            drive_manifest("acme.noclient", &base, &["127.0.0.1"], ""),
            Tier::Dev,
        )
        .start()
        .unwrap();
    for p in ["acme.drive", "acme.nonet", "acme.noclient"] {
        kernel.consent(p, true).unwrap();
    }
    Env {
        kernel,
        provider,
        browser,
        secrets,
    }
}

fn as_plugin(id: &str) -> CallContext {
    CallContext {
        caller: Caller::Plugin(id.into()),
        ..Default::default()
    }
}

async fn begin(k: &Kernel, command: &str) -> String {
    let r = k
        .call(
            CallContext::default(),
            "broker.beginInvocation",
            json!({ "command": command, "source": "menu" }),
        )
        .await
        .unwrap();
    r["invocationId"].as_str().unwrap().to_owned()
}

async fn end(k: &Kernel, id: &str) {
    k.call(
        CallContext::default(),
        "broker.endInvocation",
        json!({ "invocationId": id }),
    )
    .await
    .unwrap();
}

fn auth(k: &Kernel) -> Arc<Auth> {
    k.service::<Auth>().unwrap()
}

async fn token(k: &Kernel, plugin: &str) -> Result<String, AuthError> {
    let (a, p) = (auth(k), plugin.to_owned());
    tokio::task::spawn_blocking(move || a.token(&p, "google"))
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_in_refresh_and_sign_out() {
    let e = env(false);
    let k = &e.kernel;
    let status = k
        .call(
            as_plugin("acme.drive"),
            "auth.status",
            json!({ "provider": "google" }),
        )
        .await
        .unwrap();
    assert_eq!(status, json!({ "signedIn": false }));
    assert_eq!(token(k, "acme.drive").await, Err(AuthError::NotSignedIn));

    let inv = begin(k, "acme.drive.signIn").await;
    let r = k
        .call(
            as_plugin("acme.drive"),
            "auth.authorize",
            json!({ "provider": "google" }),
        )
        .await
        .unwrap();
    end(k, &inv).await;
    assert_eq!(r, json!({ "account": "me@example.com" }));

    // The authorization request: PKCE S256, loopback redirect, scopes, and
    // extra parameters that cannot override the flow's own.
    let opened = Url::parse(&e.browser.opened.lock()[0]).unwrap();
    let q: Vec<(String, String)> = opened.query_pairs().into_owned().collect();
    let get = |k: &str| {
        q.iter()
            .filter(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(get("code_challenge_method"), ["S256"]);
    assert_eq!(get("response_type"), ["code"]);
    assert_eq!(get("scope"), ["drive.readonly"]);
    assert_eq!(get("access_type"), ["offline"]);
    assert_eq!(get("state").len(), 1);
    assert!(get("redirect_uri")[0].starts_with("http://127.0.0.1:"));

    // Stored in the plugin's own namespace, never handed to it as such.
    let stored = e
        .secrets
        .get("atomo/acme.drive", "auth/google")
        .unwrap()
        .unwrap();
    assert!(stored.contains("rt-1"));

    let status = k
        .call(
            as_plugin("acme.drive"),
            "auth.status",
            json!({ "provider": "google" }),
        )
        .await
        .unwrap();
    assert_eq!(
        status,
        json!({ "signedIn": true, "account": "me@example.com" })
    );

    // `at-1` expires within the margin: the first token is a refresh, the
    // second is the cached one.
    assert_eq!(token(k, "acme.drive").await.unwrap(), "at-r1");
    assert_eq!(token(k, "acme.drive").await.unwrap(), "at-r1");
    assert_eq!(e.provider.mock.requests("/token").len(), 2);

    // Another plugin's frontend sees none of it.
    let other = k
        .call(
            as_plugin("acme.noclient"),
            "auth.status",
            json!({ "provider": "google" }),
        )
        .await
        .unwrap();
    assert_eq!(other, json!({ "signedIn": false }));

    k.call(
        as_plugin("acme.drive"),
        "auth.signOut",
        json!({ "provider": "google" }),
    )
    .await
    .unwrap();
    let revoked = e.provider.mock.requests("/revoke");
    assert_eq!(revoked.len(), 1);
    assert_eq!(revoked[0].form()["token"], "rt-1");
    assert!(e
        .secrets
        .get("atomo/acme.drive", "auth/google")
        .unwrap()
        .is_none());
    assert_eq!(token(k, "acme.drive").await, Err(AuthError::NotSignedIn));
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_in_needs_the_user_consented_hosts_and_a_client() {
    let e = env(false);
    let k = &e.kernel;
    let authorize = |plugin: &str| {
        let plugin = plugin.to_owned();
        async move {
            k.call(
                as_plugin(&plugin),
                "auth.authorize",
                json!({ "provider": "google" }),
            )
            .await
            .unwrap_err()
        }
    };
    // Not inside a command the user ran.
    assert_eq!(authorize("acme.drive").await.code, "forbidden");
    let outside = CallContext {
        caller: Caller::Plugin("acme.drive".into()),
        ..Default::default()
    };
    let err = k
        .call(
            outside,
            "auth.authorize",
            json!({ "provider": "google", "plugin": "acme.drive" }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "forbidden");
    // The invocation of one plugin's command does not let another sign in.
    let inv = begin(k, "acme.drive.signIn").await;
    assert_eq!(authorize("acme.nonet").await.code, "forbidden");
    end(k, &inv).await;

    let inv = begin(k, "acme.nonet.signIn").await;
    let err = authorize("acme.nonet").await;
    end(k, &inv).await;
    assert_eq!(err.code, "forbidden", "{err:?}");
    assert!(err.message.contains("127.0.0.1"), "{}", err.message);

    let inv = begin(k, "acme.noclient.signIn").await;
    let err = authorize("acme.noclient").await;
    end(k, &inv).await;
    assert_eq!(err.code, "invalid_settings");
    assert_eq!(
        err.data.unwrap()["errors"]["acme.noclient.clientId"],
        "required"
    );

    let err = k
        .call(
            as_plugin("acme.drive"),
            "auth.status",
            json!({ "provider": "nope" }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "not_found");
    assert!(
        e.browser.opened.lock().is_empty(),
        "nothing reached the browser"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forged_state_fails_the_sign_in() {
    let e = env(true);
    let k = &e.kernel;
    let inv = begin(k, "acme.drive.signIn").await;
    let err = k
        .call(
            as_plugin("acme.drive"),
            "auth.authorize",
            json!({ "provider": "google" }),
        )
        .await
        .unwrap_err();
    end(k, &inv).await;
    assert_eq!(err.code, "unauthorized");
    assert!(err.message.contains("state"));
    assert!(e.provider.mock.requests("/token").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_refresh_token_signs_out() {
    let e = env(false);
    let k = &e.kernel;
    let expired = json!({
        "accessToken": "old", "refreshToken": "rt-gone", "expiresAtMs": 1,
        "scopes": ["drive.readonly"]
    });
    e.secrets
        .set("atomo/acme.drive", "auth/google", &expired.to_string())
        .unwrap();
    assert_eq!(token(k, "acme.drive").await, Err(AuthError::NotSignedIn));
    assert!(e
        .secrets
        .get("atomo/acme.drive", "auth/google")
        .unwrap()
        .is_none());

    // Tokens granted for other scopes than the manifest now asks for don't count.
    let stale = json!({ "accessToken": "a", "refreshToken": "rt-1", "scopes": ["old"] });
    e.secrets
        .set("atomo/acme.drive", "auth/google", &stale.to_string())
        .unwrap();
    assert_eq!(token(k, "acme.drive").await, Err(AuthError::NotSignedIn));
    assert_eq!(token(k, "acme.nope").await, Err(AuthError::UnknownProvider));
}

fn client(k: &Kernel, limits: HttpLimits) -> HttpClient {
    HttpClient::new(
        k.broker().clone(),
        HttpOptions {
            limits,
            allow_loopback_http: true,
        },
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn the_client_checks_every_hop() {
    let e = env(false);
    let other = Mock::start(|req| {
        let auth = req
            .headers
            .get("authorization")
            .cloned()
            .unwrap_or_default();
        (200, vec![], format!("other saw `{auth}`").into_bytes())
    });
    let target = other.url("/landing");
    let origin = Mock::start(move |req| match req.path.as_str() {
        "/hop" => (302, vec![("location".into(), "/final".into())], vec![]),
        "/final" => (200, vec![("x-thing".into(), "1".into())], b"hello".to_vec()),
        "/away" => (307, vec![("location".into(), target.clone())], vec![]),
        "/evil" => (
            302,
            vec![("location".into(), "https://evil.example/".into())],
            vec![],
        ),
        "/big" => (200, vec![], vec![b'x'; 4096]),
        "/loop" => (302, vec![("location".into(), "/loop".into())], vec![]),
        _ => (404, vec![], vec![]),
    });
    let k = e.kernel.clone();
    let limits = HttpLimits {
        max_response_body: 1024,
        ..Default::default()
    };
    let http = client(&k, limits);
    let (o, plugin) = (origin.url(""), "acme.drive");
    tokio::task::spawn_blocking(move || {
        let get = |path: &str| {
            http.fetch(
                plugin,
                HttpRequest::new("GET", &format!("{o}{path}")).header("Authorization", "Bearer t"),
                None,
            )
        };
        let r = get("/hop").unwrap();
        assert_eq!((r.status, r.body.as_slice()), (200, &b"hello"[..]));
        assert_eq!(r.header("X-Thing"), Some("1"));
        // A redirect to another port drops the credentials.
        let r = get("/away").unwrap();
        assert_eq!(String::from_utf8(r.body).unwrap(), "other saw ``");
        // A redirect to a host the plugin may not reach is refused.
        assert!(matches!(get("/evil"), Err(HttpError::Denied(_))));
        assert_eq!(get("/big"), Err(HttpError::TooLarge));
        assert!(matches!(get("/loop"), Err(HttpError::Network(m)) if m.contains("redirects")));
        assert!(matches!(
            http.fetch(
                plugin,
                HttpRequest::new("GET", "https://example.com/"),
                None
            ),
            Err(HttpError::Denied(_))
        ));
        assert!(matches!(
            http.fetch(
                "acme.nonet",
                HttpRequest::new("GET", &format!("{o}/final")),
                None
            ),
            Err(HttpError::Denied(_))
        ));
        for bad in [
            HttpRequest::new("TRACE", &format!("{o}/final")),
            HttpRequest::new("GET", &format!("{o}/final")).header("Host", "evil"),
            HttpRequest::new("GET", &format!("{o}/final")).header("x", "a\r\nb: c"),
            HttpRequest::new("GET", "http://user:pw@127.0.0.1/"),
        ] {
            assert!(matches!(
                http.fetch(plugin, bad, None),
                Err(HttpError::InvalidRequest(_))
            ));
        }
    })
    .await
    .unwrap();
    // Every decision about the plugin was audited.
    let log = k.broker().audit_log(Some("acme.drive"), 100).unwrap();
    assert!(log
        .iter()
        .any(|e| e.right == "net" && e.decision == "deny" && e.resource == "evil.example"));
    assert!(log
        .iter()
        .any(|e| e.right == "net" && e.decision == "allow"));
}

#[test]
fn plain_http_needs_the_test_flag() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let k = Kernel::builder(rt.handle().clone()).start().unwrap();
    let http = HttpClient::new(k.broker().clone(), HttpOptions::default());
    assert!(matches!(
        http.check("x", "http://127.0.0.1:1/"),
        Err(HttpError::Denied(m)) if m.contains("not https")
    ));
}
