//! Where guest log lines go.

use std::sync::Arc;

use parking_lot::Mutex;

use crate::bindings::Level;

/// Where guest logs go: `(plugin, level, message)`.
pub type LogSink = Arc<dyn Fn(&str, Level, &str) + Send + Sync>;

pub fn level_name(level: Level) -> &'static str {
    match level {
        Level::Trace => "trace",
        Level::Debug => "debug",
        Level::Info => "info",
        Level::Warn => "warn",
        Level::Error => "error",
    }
}

/// The default log sink: the process's stderr, tagged with the plugin.
pub fn stderr_log() -> LogSink {
    Arc::new(|plugin, level, message| {
        eprintln!("[atomo:{plugin}] {}: {message}", level_name(level));
    })
}

/// A log sink that remembers lines (tests).
pub fn memory_log() -> (LogSink, Arc<Mutex<Vec<String>>>) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let l = lines.clone();
    (
        Arc::new(move |plugin, level, message| {
            l.lock()
                .push(format!("{plugin} {} {message}", level_name(level)));
        }),
        lines,
    )
}
