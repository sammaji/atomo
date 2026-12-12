//! The generation queue: jobs keyed by thumbnail key, so concurrent requests
//! for the same thumbnail share one generation.

use std::collections::HashMap;

use atomo_vfs::{Entry, Url};
use tokio_util::sync::CancellationToken;

use crate::service::{Chosen, Config};

/// A requester to notify when a job finishes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Waiter {
    /// As requested.
    pub uri: String,
    /// The VFS key of `uri`, for matching cancellations.
    pub uri_key: String,
    pub size: u32,
    pub scale: u32,
}

pub(crate) struct Job {
    pub key: String,
    pub uri: Url,
    pub entry: Entry,
    pub edge: u32,
    /// Whether the result may be cached across requests (known entry version).
    pub persist: bool,
    pub gens: Chosen,
    pub priority: i32,
    /// Recency: among equal priorities the highest runs first.
    pub seq: u64,
    pub waiters: Vec<Waiter>,
}

pub(crate) struct Running {
    /// The non-local scheme whose slot this job holds.
    pub slot: Option<String>,
    pub cancel: CancellationToken,
    pub waiters: Vec<Waiter>,
}

#[derive(Default)]
pub(crate) struct Sched {
    pub queue: Vec<Job>,
    pub running: HashMap<String, Running>,
    pub per_scheme: HashMap<String, usize>,
    pub batches: u64,
}

impl Sched {
    /// Queue a job, or merge it into a queued or running one with the same key.
    pub fn enqueue(&mut self, mut job: Job) {
        if let Some(r) = self.running.get_mut(&job.key) {
            if !r.cancel.is_cancelled() {
                for w in job.waiters.drain(..) {
                    if !r.waiters.contains(&w) {
                        r.waiters.push(w);
                    }
                }
                return;
            }
        }
        if let Some(q) = self.queue.iter_mut().find(|q| q.key == job.key) {
            q.priority = q.priority.max(job.priority);
            q.seq = q.seq.max(job.seq);
            for w in job.waiters {
                if !q.waiters.contains(&w) {
                    q.waiters.push(w);
                }
            }
            return;
        }
        self.queue.push(job);
    }

    /// The best queued job that fits the concurrency caps, marked running.
    pub fn start_next(&mut self, config: &Config) -> Option<(Job, CancellationToken)> {
        if self.running.len() >= config.max_concurrency {
            return None;
        }
        let local = |scheme: &str| config.local_schemes.iter().any(|l| l == scheme);
        let best = self
            .queue
            .iter()
            .enumerate()
            .filter(|(_, j)| !self.running.contains_key(&j.key))
            .filter(|(_, j)| {
                let scheme = j.uri.scheme();
                local(scheme)
                    || self.per_scheme.get(scheme).copied().unwrap_or(0) < config.remote_concurrency
            })
            .max_by_key(|(_, j)| (j.priority, j.seq))
            .map(|(i, _)| i)?;
        let mut job = self.queue.swap_remove(best);
        let scheme = job.uri.scheme().to_owned();
        let slot = (!local(&scheme)).then(|| {
            *self.per_scheme.entry(scheme.clone()).or_default() += 1;
            scheme
        });
        let cancel = CancellationToken::new();
        self.running.insert(
            job.key.clone(),
            Running {
                slot,
                cancel: cancel.clone(),
                waiters: std::mem::take(&mut job.waiters),
            },
        );
        Some((job, cancel))
    }

    /// Mark a job finished, freeing its scheme slot; returns its waiters.
    pub fn finish(&mut self, key: &str) -> Vec<Waiter> {
        let Some(r) = self.running.remove(key) else {
            return Vec::new();
        };
        if let Some(n) = r.slot.as_ref().and_then(|s| self.per_scheme.get_mut(s)) {
            *n = n.saturating_sub(1);
        }
        r.waiters
    }

    /// Drop waiters for the given URI keys; running jobs nobody waits for
    /// any more are cancelled. Returns how many waiters were dropped.
    pub fn withdraw(&mut self, uri_keys: &[String]) -> usize {
        let gone = |w: &Waiter| uri_keys.contains(&w.uri_key);
        let mut n = 0;
        self.queue.retain_mut(|job| {
            let before = job.waiters.len();
            job.waiters.retain(|w| !gone(w));
            n += before - job.waiters.len();
            !job.waiters.is_empty()
        });
        for r in self.running.values_mut() {
            let before = r.waiters.len();
            r.waiters.retain(|w| !gone(w));
            n += before - r.waiters.len();
            if r.waiters.is_empty() {
                r.cancel.cancel();
            }
        }
        n
    }
}
