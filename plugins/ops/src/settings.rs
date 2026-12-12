//! Typed access to the `ops.*` settings. Missing or malformed values fall
//! back to the defaults the manifest declares.

use std::sync::Arc;

use serde_json::Value;

/// Setting lookup by key.
pub type SettingsFn = Arc<dyn Fn(&str) -> Option<Value> + Send + Sync>;

pub const PROTECTED_SETTING: &str = "ops.protectedFolders";
const CONFIRM_TRASH: &str = "ops.confirmTrash";
const MAX_ITEMS: &str = "ops.circuitBreaker.maxItems";
const MAX_BYTES: &str = "ops.circuitBreaker.maxBytes";
const PARALLEL_JOBS: &str = "ops.parallelJobs";
const UNDO_LIMIT: &str = "ops.undoLimit";
const BACKUP_MAX: &str = "ops.backupStoreMaxBytes";

pub const DEFAULT_MAX_ITEMS: u64 = 100;
pub const DEFAULT_MAX_BYTES: u64 = 1 << 30;
pub const DEFAULT_UNDO_LIMIT: u64 = 100;
pub const DEFAULT_BACKUP_MAX: u64 = 1 << 30;
pub const DEFAULT_LOCAL_PARALLEL: u64 = 2;

#[derive(Clone)]
pub(crate) struct Settings(SettingsFn);

impl Settings {
    pub fn new(lookup: SettingsFn) -> Self {
        Settings(lookup)
    }

    fn u64(&self, key: &str, default: u64) -> u64 {
        (self.0)(key).and_then(|v| v.as_u64()).unwrap_or(default)
    }

    pub fn confirm_trash(&self) -> bool {
        (self.0)(CONFIRM_TRASH)
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    /// Circuit breaker thresholds: `(items, bytes)`.
    pub fn circuit_breaker(&self) -> (u64, u64) {
        (
            self.u64(MAX_ITEMS, DEFAULT_MAX_ITEMS),
            self.u64(MAX_BYTES, DEFAULT_MAX_BYTES),
        )
    }

    /// Jobs running at once on the local disk (at least one).
    pub fn local_parallel_jobs(&self) -> u64 {
        self.u64(PARALLEL_JOBS, DEFAULT_LOCAL_PARALLEL).max(1)
    }

    /// Records kept on the undo stack (at least one).
    pub fn undo_limit(&self) -> u64 {
        self.u64(UNDO_LIMIT, DEFAULT_UNDO_LIMIT).max(1)
    }

    pub fn backup_store_max_bytes(&self) -> u64 {
        self.u64(BACKUP_MAX, DEFAULT_BACKUP_MAX)
    }

    /// The `ops.protectedFolders` entries, as written.
    pub fn protected_folders(&self) -> Vec<String> {
        (self.0)(PROTECTED_SETTING)
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect()
    }
}
