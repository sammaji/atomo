//! Failure accounting for one plugin: repeated traps put it into exponential
//! backoff, and an input that trapped twice is refused without running.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

const TRAP_WINDOW: Duration = Duration::from_secs(60);
const TRAPS_BEFORE_BACKOFF: usize = 3;
const BACKOFF_MIN: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(300);
const POISON_AFTER: u32 = 2;
/// Bounds the memory a plugin failing on many distinct inputs can pin.
const POISON_CAP: usize = 4096;

/// Why a call is refused before it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    BackingOff { retry: Duration },
    Poisoned,
}

pub struct Health {
    traps: VecDeque<Instant>,
    backoff: Duration,
    until: Option<Instant>,
    poison: HashMap<String, u32>,
}

impl Default for Health {
    fn default() -> Self {
        Health {
            traps: VecDeque::new(),
            backoff: BACKOFF_MIN,
            until: None,
            poison: HashMap::new(),
        }
    }
}

impl Health {
    pub fn refusal(&self, key: Option<&str>, now: Instant) -> Option<Refusal> {
        if let Some(until) = self.until.filter(|u| *u > now) {
            return Some(Refusal::BackingOff { retry: until - now });
        }
        key.and_then(|k| self.poison.get(k))
            .filter(|n| **n >= POISON_AFTER)
            .map(|_| Refusal::Poisoned)
    }

    /// Record a trap. Returns the backoff that starts now, if any.
    pub fn trapped(&mut self, key: Option<&str>, now: Instant) -> Option<Duration> {
        self.forget_old(now);
        self.traps.push_back(now);
        if let Some(k) = key {
            if self.poison.len() >= POISON_CAP {
                self.poison.clear();
            }
            *self.poison.entry(k.to_owned()).or_default() += 1;
        }
        if self.traps.len() < TRAPS_BEFORE_BACKOFF {
            return None;
        }
        let backoff = self.backoff;
        self.until = Some(now + backoff);
        self.backoff = (backoff * 2).min(BACKOFF_MAX);
        self.traps.clear();
        Some(backoff)
    }

    /// Record a call that did not trap; a quiet plugin leaves backoff.
    pub fn succeeded(&mut self, now: Instant) {
        self.forget_old(now);
        if self.traps.is_empty() && self.until.is_some_and(|u| u <= now) {
            self.until = None;
            self.backoff = BACKOFF_MIN;
        }
    }

    fn forget_old(&mut self, now: Instant) {
        while self.traps.front().is_some_and(|t| now - *t > TRAP_WINDOW) {
            self.traps.pop_front();
        }
    }
}
