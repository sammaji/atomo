//! The `exec.run` method's params and result.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// `exec.run`: run one declared program, without a shell.
#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ExecRunParams {
    /// A program the plugin's `exec` permission lists: a bare name (looked
    /// up on the trusted `PATH`) or an absolute path, exactly as declared.
    pub program: String,
    /// Passed verbatim (no shell, no expansion).
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub args: Vec<String>,
    /// Working directory: a `file:` URI the plugin may read. Defaults to
    /// the system's temporary directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cwd: Option<String>,
    /// Written to the program's standard input, which is closed otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stdin: Option<String>,
    /// Kill the program after this long (default 30 s, at most 10 min).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, as = "Option<f64>")]
    pub timeout_ms: Option<u64>,
    /// The plugin an in-realm frontend runs it for (set by the shell; a
    /// bridged caller's own identity always wins).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub plugin: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ExecRunResult {
    /// The exit code; `null` when the program was killed by a signal
    /// (including on timeout).
    pub code: Option<i32>,
    /// Standard output, decoded as UTF-8 (invalid sequences replaced).
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    /// Output past the cap (16 MiB per stream) was dropped.
    pub truncated: bool,
}
