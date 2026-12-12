//! Per-plugin limits from the manifest, clamped by the host.

use std::time::Duration;

use atomo_kernel::atomo_manifest::{BackendLimits, Concurrency};

#[derive(Debug, Clone)]
pub struct Limits {
    pub memory: usize,
    pub timeout: Duration,
    pub concurrency: usize,
}

impl Limits {
    pub const DEFAULT_MEMORY_MIB: u64 = 128;
    pub const DEFAULT_TIMEOUT_MS: u64 = 3000;
    pub const MAX_TIMEOUT_MS: u64 = 60_000;

    pub fn from_manifest(
        limits: Option<&BackendLimits>,
        concurrency: Option<Concurrency>,
        max_memory: usize,
    ) -> Limits {
        let limits = limits.copied().unwrap_or_default();
        let memory = (limits.memory_mib.unwrap_or(Self::DEFAULT_MEMORY_MIB) << 20) as usize;
        let timeout = limits
            .call_timeout_ms
            .unwrap_or(Self::DEFAULT_TIMEOUT_MS)
            .clamp(10, Self::MAX_TIMEOUT_MS);
        Limits {
            memory: memory.clamp(1 << 20, max_memory),
            timeout: Duration::from_millis(timeout),
            concurrency: match concurrency {
                Some(Concurrency::Serial) => 1,
                Some(Concurrency::Parallel) | None => std::thread::available_parallelism()
                    .map_or(4, |n| n.get())
                    .clamp(2, 16),
            },
        }
    }
}
