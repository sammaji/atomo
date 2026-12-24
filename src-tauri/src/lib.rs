mod events;
mod ipc;
mod vfs;

use std::sync::{Arc, OnceLock};

use tauri::Emitter;

use events::EventBus;
use ipc::vfs_commands::{
    vfs_cancel_op, vfs_copy, vfs_delete, vfs_home_dir, vfs_list, vfs_mkdir, vfs_move, vfs_read,
    vfs_rename, vfs_stat, vfs_unwatch, vfs_watch, vfs_write,
};
use vfs::local::LocalProvider;
#[cfg(debug_assertions)]
use vfs::mem::MemProvider;
use vfs::watch::WatchSessions;
use vfs::VfsEngine;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // The webview emitter isn't available until the app is built, but the
    // event bus (and the engine it's wired into) must exist before then so
    // the `vfs://` protocol can be registered on the builder. Bridge the two
    // with a cell filled in from `.setup()`.
    let app_handle_cell: Arc<OnceLock<tauri::AppHandle>> = Arc::new(OnceLock::new());
    let cell_for_emit = app_handle_cell.clone();
    let events = EventBus::new(Arc::new(move |batch| {
        if let Some(handle) = cell_for_emit.get() {
            let _ = handle.emit("atomo://fs", batch);
        }
    }));

    let engine = Arc::new(VfsEngine::new(events.clone()));
    engine.register_provider(Arc::new(LocalProvider::new()));
    #[cfg(debug_assertions)]
    engine.register_provider(Arc::new(MemProvider::new()));

    let watches = Arc::new(WatchSessions::new());
    let watches_for_destroy = watches.clone();
    let protocol_engine = engine.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(engine)
        .manage(watches)
        .manage(events)
        .register_asynchronous_uri_scheme_protocol(
            "vfs",
            ipc::vfs_protocol_handler(protocol_engine),
        )
        .on_window_event(move |_window, event| {
            if let tauri::WindowEvent::Destroyed = event {
                watches_for_destroy.unwatch_all();
            }
        })
        .setup(move |app| {
            let _ = app_handle_cell.set(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            vfs_stat,
            vfs_list,
            vfs_read,
            vfs_write,
            vfs_mkdir,
            vfs_delete,
            vfs_rename,
            vfs_copy,
            vfs_move,
            vfs_cancel_op,
            vfs_watch,
            vfs_unwatch,
            vfs_home_dir,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
