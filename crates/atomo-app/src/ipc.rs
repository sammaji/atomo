//! The four Tauri commands the webview may call, and the per-document session
//! secret that gates every call after `kernel_hello`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use atomo_kernel::{CallContext, Caller, ErrorCode, EventSink, KernelError};
use atomo_listing::Listings;
use atomo_protocol::Hello;
use serde_json::Value;
use tauri::ipc::{Channel, Response};
use tauri::{State, Webview};

use crate::{dev_reload, Core, STARTED};

/// Session secret per webview label. A top-level page load clears the entry
/// (see `main`), so each document says hello exactly once.
#[derive(Default)]
pub struct Sessions(Mutex<HashMap<String, String>>);

impl Sessions {
    pub fn end(&self, webview: &str) {
        self.0.lock().unwrap().remove(webview);
    }

    fn check(&self, webview: &Webview, token: &str) -> Result<(), KernelError> {
        let ok = self
            .0
            .lock()
            .unwrap()
            .get(webview.label())
            .is_some_and(|s| s == token);
        if ok {
            return Ok(());
        }
        eprintln!(
            "[atomo] rejected kernel call from webview `{}`: bad session token",
            webview.label()
        );
        Err(KernelError::new(
            ErrorCode::Unauthorized,
            "invalid session token",
        ))
    }
}

fn new_secret() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("OS randomness");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn home_uri() -> String {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from);
    home.and_then(|h| url::Url::from_directory_path(h).ok())
        .map_or_else(|| "file:///".into(), String::from)
}

#[tauri::command]
pub fn kernel_hello(webview: Webview, sessions: State<'_, Sessions>) -> Result<Hello, KernelError> {
    let mut map = sessions.0.lock().unwrap();
    if map.contains_key(webview.label()) {
        // The shell's boot code says hello once per document; a second hello
        // means something else reached IPC, so it must not learn the secret.
        eprintln!(
            "[atomo] SECURITY: repeated kernel_hello from webview `{}`",
            webview.label()
        );
        return Err(KernelError::new(
            ErrorCode::Unauthorized,
            "kernel_hello is single-use",
        ));
    }
    let secret = new_secret();
    map.insert(webview.label().to_owned(), secret.clone());
    Ok(Hello {
        secret,
        platform: std::env::consts::OS.into(),
        home_uri: home_uri(),
        uptime_ms: STARTED
            .get()
            .map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0),
    })
}

/// The shell relays calls from sandboxed plugin halves with `asPlugin`, the
/// identity its bridge bound to that plugin's port. Such calls reach only API
/// methods and act with that plugin's grants. The session secret still gates
/// the call, so only the shell can relay.
fn call_context(as_plugin: Option<String>, sink: Option<EventSink>) -> CallContext {
    CallContext {
        sink,
        caller: as_plugin.map_or(Caller::Shell, Caller::Plugin),
    }
}

#[tauri::command]
pub async fn kernel_call(
    webview: Webview,
    sessions: State<'_, Sessions>,
    core: State<'_, Core>,
    method: String,
    params: Value,
    token: String,
    as_plugin: Option<String>,
) -> Result<Value, KernelError> {
    sessions.check(&webview, &token)?;
    dev_reload::on_call(&method, &params);
    let kernel = core.kernel.clone();
    let ctx = call_context(as_plugin, None);
    core.runtime
        .spawn(async move { kernel.call(ctx, &method, params).await })
        .await
        .map_err(|e| KernelError::internal(e.to_string()))?
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri command arguments are the IPC payload.
pub async fn kernel_subscribe(
    webview: Webview,
    sessions: State<'_, Sessions>,
    core: State<'_, Core>,
    topic: String,
    params: Value,
    channel: Channel<Value>,
    token: String,
    as_plugin: Option<String>,
) -> Result<Value, KernelError> {
    sessions.check(&webview, &token)?;
    let sink: EventSink = Arc::new(move |event| {
        let _ = channel.send(event);
    });
    let kernel = core.kernel.clone();
    let ctx = call_context(as_plugin, Some(sink));
    core.runtime
        .spawn(async move { kernel.call(ctx, &topic, params).await })
        .await
        .map_err(|e| KernelError::internal(e.to_string()))?
}

/// Row windows travel as a raw binary body, not JSON: this is the hot path
/// of scrolling a large folder.
#[tauri::command]
pub fn listing_rows(
    webview: Webview,
    sessions: State<'_, Sessions>,
    core: State<'_, Core>,
    listing_id: u32,
    start: u32,
    end: u32,
    token: String,
) -> Result<Response, KernelError> {
    sessions.check(&webview, &token)?;
    let listings = core
        .kernel
        .service::<Listings>()
        .ok_or_else(|| KernelError::not_found("listing plugin"))?;
    Ok(Response::new(listings.rows(listing_id, start, end)?))
}
