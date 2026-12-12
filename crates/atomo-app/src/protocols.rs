//! Custom URI-scheme protocols. File bytes never cross IPC: `atomo-thumb`
//! serves the thumbnail cache, `atomo-fs` serves preview capability URLs and
//! `atomo-plugin` serves sandboxed plugin frontends their own origin.
//!
//! All are registered with Tauri's asynchronous API because synchronous
//! handlers run on the main thread. The request logic (URL forms, Range,
//! size caps, headers) lives in Tauri-free code; this only adapts requests
//! and responses.

use atomo_kernel::atomo_manifest::FrontendRuntime;
use atomo_kernel::PluginState;
use atomo_preview::Served;
use tauri::http::{header, Method, Request, Response};
use tauri::{AppHandle, Manager, Runtime, UriSchemeResponder};

use crate::{plugin_protocol, Core};

#[derive(Clone, Copy)]
pub enum BytesScheme {
    /// `atomo-thumb://localhost/<key>`: the thumbnail cache.
    Thumb,
    /// `atomo-fs://localhost/<token>/<name>`: preview capability URLs.
    Fs,
}

fn respond(responder: UriSchemeResponder, served: Served, cors: bool) {
    let mut response = Response::builder().status(served.status);
    for (name, value) in &served.headers {
        response = response.header(*name, value);
    }
    if cors {
        for (name, value) in atomo_preview::http::CORS_HEADERS {
            response = response.header(*name, *value);
        }
    }
    let response = response
        .body(served.body)
        .unwrap_or_else(|_| Response::new(Vec::new()));
    responder.respond(response);
}

pub fn serve_bytes<R: Runtime>(
    scheme: BytesScheme,
    app: &AppHandle<R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let cors = matches!(scheme, BytesScheme::Fs);
    let head = request.method() == Method::HEAD;
    if cors && request.method() == Method::OPTIONS {
        return respond(responder, atomo_preview::http::preflight(), cors);
    }
    if request.method() != Method::GET && !head {
        return respond(responder, Served::error(405), cors);
    }
    // The kernel starts in `setup`; a request before that gets a retryable error.
    let Some(core) = app.try_state::<Core>() else {
        return respond(responder, Served::error(503), cors);
    };
    let kernel = core.kernel.clone();
    let uri = request.uri().to_string();
    let range = request
        .headers()
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    core.runtime.spawn(async move {
        let served = match scheme {
            BytesScheme::Thumb => match kernel.service::<atomo_thumbnails::Thumbnails>() {
                Some(t) => t.handle(&uri, head).await,
                None => Served::error(503),
            },
            BytesScheme::Fs => match kernel.service::<atomo_preview::Preview>() {
                Some(p) => p.handle(&uri, range.as_deref(), head).await,
                None => Served::error(503),
            },
        };
        respond(responder, served, cors);
    });
}

/// `atomo-plugin://<label>/<path>`: the sandbox bootstrap and plugin assets,
/// each response with its own CSP.
pub fn serve_plugin<R: Runtime>(
    app: &AppHandle<R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let head = request.method() == Method::HEAD;
    if request.method() != Method::GET && !head {
        return respond(responder, Served::error(405), false);
    }
    let Some(target) = plugin_protocol::parse_url(&request.uri().to_string()) else {
        return respond(responder, Served::error(404), false);
    };
    let Some(core) = app.try_state::<Core>() else {
        return respond(responder, Served::error(503), false);
    };
    let kernel = core.kernel.clone();
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    core.runtime.spawn_blocking(move || {
        let registry = kernel.registry();
        let lookup = registry
            .plugins
            .iter()
            .find(|p| Some(p.id.as_str()) == target.plugin.as_deref())
            .map(|p| plugin_protocol::PluginLookup {
                sandboxed: p.frontend == Some(FrontendRuntime::Sandbox)
                    && !matches!(
                        p.state,
                        PluginState::Invalid | PluginState::Unresolved | PluginState::Disabled
                    ),
                dir: kernel.plugin_dir(&p.id),
            });
        let served = plugin_protocol::serve(&target, lookup, origin.as_deref(), head);
        respond(responder, served, false);
    });
}
