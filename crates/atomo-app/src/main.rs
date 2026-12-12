//! The desktop app: Tauri provides the window, the webview and IPC; plugins
//! run in the kernel. The webview reaches the kernel through exactly four
//! commands (see `ipc`), and file bytes through custom protocols (see
//! `protocols`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dev_reload;
mod ipc;
mod plugin_protocol;
mod plugins;
mod protocols;

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

use atomo_kernel::{Kernel, KernelConfig};
use protocols::BytesScheme;
use tauri::webview::PageLoadEvent;
use tauri::Manager;

/// The kernel and the Tokio runtime its plugins run on (Tauri-managed state).
pub struct Core {
    pub kernel: Kernel,
    pub runtime: tokio::runtime::Runtime,
}

pub static STARTED: OnceLock<Instant> = OnceLock::new();

/// `--dev-plugins DIR` (repeatable) and `ATOMO_DEV_PLUGINS` (a path list).
fn dev_plugin_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("ATOMO_DEV_PLUGINS")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    let mut args = std::env::args();
    while let Some(a) = args.next() {
        if a == "--dev-plugins" {
            dirs.extend(args.next().map(Into::into));
        }
    }
    dirs
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("atomo-kernel")
        .build()?;
    let paths = app.path();
    let config = KernelConfig {
        data_dir: paths.app_data_dir().ok(),
        config_dir: paths.app_config_dir().ok(),
        cache_dir: paths.app_cache_dir().ok(),
        safe_mode: std::env::args().any(|a| a == "--safe-mode"),
    };
    let dev_dirs = dev_plugin_dirs();
    let started = Instant::now();
    let kernel = plugins::start_kernel(runtime.handle().clone(), config, &dev_dirs)
        .map_err(|e| e.to_string())?;
    println!(
        "[atomo] kernel started in {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    if !dev_dirs.is_empty() {
        dev_reload::start(kernel.clone());
    }
    app.manage(Core { kernel, runtime });
    Ok(())
}

fn main() {
    STARTED.get_or_init(Instant::now);
    tauri::Builder::default()
        .manage(ipc::Sessions::default())
        .register_asynchronous_uri_scheme_protocol(atomo_thumbnails::SCHEME, |ctx, req, res| {
            protocols::serve_bytes(BytesScheme::Thumb, ctx.app_handle(), req, res)
        })
        .register_asynchronous_uri_scheme_protocol(atomo_preview::SCHEME, |ctx, req, res| {
            protocols::serve_bytes(BytesScheme::Fs, ctx.app_handle(), req, res)
        })
        .register_asynchronous_uri_scheme_protocol(plugin_protocol::SCHEME, |ctx, req, res| {
            protocols::serve_plugin(ctx.app_handle(), req, res)
        })
        .setup(setup)
        // One hello per document: a top-level navigation (reload, dev-server
        // refresh) starts a new session. Plugin frames cannot trigger this.
        .on_page_load(|webview, payload| {
            if payload.event() == PageLoadEvent::Started {
                if let Some(sessions) = webview.try_state::<ipc::Sessions>() {
                    sessions.end(webview.label());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            ipc::kernel_hello,
            ipc::kernel_call,
            ipc::kernel_subscribe,
            ipc::listing_rows
        ])
        .run(tauri::generate_context!())
        .expect("error while running Atomo");
}
