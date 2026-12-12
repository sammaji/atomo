//! Throttles: a token bucket per plugin for destructive requests, and a
//! concurrency slot per device so jobs on one disk or server queue up.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use atomo_kernel::{ErrorCode, KernelError, KernelResult};
use atomo_vfs::uri;
use parking_lot::Mutex;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::Engine;
use crate::model::{OpKind, Origin, Plan};

/// Destructive requests a plugin may make in a burst.
const RATE_BURST: f64 = 30.0;
/// Tokens regained per second.
const RATE_REFILL: f64 = 0.5;

struct Bucket {
    tokens: f64,
    at: Instant,
}

#[derive(Default)]
pub(super) struct RateLimiter(Mutex<HashMap<String, Bucket>>);

impl RateLimiter {
    /// Take a token for a destructive request by a non-user principal.
    pub fn check(&self, origin: &Origin, kind: OpKind) -> KernelResult<()> {
        let destructive = matches!(
            kind,
            OpKind::Trash | OpKind::DeletePermanently | OpKind::Move
        );
        if origin.principal == "user" || !destructive {
            return Ok(());
        }
        let mut buckets = self.0.lock();
        let b = buckets.entry(origin.principal.clone()).or_insert(Bucket {
            tokens: RATE_BURST,
            at: Instant::now(),
        });
        b.tokens = (b.tokens + b.at.elapsed().as_secs_f64() * RATE_REFILL).min(RATE_BURST);
        b.at = Instant::now();
        if b.tokens < 1.0 {
            return Err(KernelError::new(
                ErrorCode::RateLimited,
                format!(
                    "{} is making destructive requests too fast; try again shortly",
                    origin.principal
                ),
            ));
        }
        b.tokens -= 1.0;
        Ok(())
    }
}

/// The concurrency key of a URI: scheme plus authority (one device/server).
fn device_key(u: &str) -> Option<String> {
    let url = uri::canonicalize(u).ok()?;
    Some(match url.host_str() {
        Some(h) if !h.is_empty() => format!("{}://{h}", url.scheme()),
        _ => url.scheme().to_owned(),
    })
}

impl Engine {
    /// One slot on every device the plan touches. Keys are taken in sorted
    /// order so two jobs never wait on each other's slots.
    pub(super) async fn acquire_slots(&self, plan: &Plan) -> Vec<OwnedSemaphorePermit> {
        let mut keys: Vec<String> = plan
            .steps
            .iter()
            .flat_map(|s| [Some(s.action.target()), s.action.source()])
            .flatten()
            .filter_map(device_key)
            .collect();
        keys.sort();
        keys.dedup();
        let mut permits = Vec::new();
        for key in keys {
            let sem = self
                .slots
                .lock()
                .entry(key.clone())
                .or_insert_with(|| {
                    // The local disk takes a few jobs at once; remote
                    // providers and other devices take one.
                    let n = if key == "file" {
                        self.settings.local_parallel_jobs()
                    } else {
                        1
                    };
                    Arc::new(Semaphore::new(n as usize))
                })
                .clone();
            if let Ok(p) = sem.acquire_owned().await {
                permits.push(p);
            }
        }
        permits
    }
}
