//! Capability tokens: each one grants reads of exactly one canonical URI.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use atomo_vfs::Url;
use parking_lot::Mutex;

use crate::DEFAULT_IDLE;

/// What a live token grants.
#[derive(Debug, Clone)]
pub(crate) struct Grant {
    pub(crate) uri: Url,
    pub(crate) mime: String,
    last_used: Instant,
}

/// The token table. A token expires once unused for the idle timeout.
pub(crate) struct Grants {
    grants: Mutex<HashMap<String, Grant>>,
    idle: Mutex<Duration>,
}

impl Default for Grants {
    fn default() -> Self {
        Grants {
            grants: Mutex::new(HashMap::new()),
            idle: Mutex::new(DEFAULT_IDLE),
        }
    }
}

/// A fresh token: 128 random bits, lowercase hex.
fn new_token() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the OS random number generator is available");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `s` has the shape of a token, checked before any table lookup.
pub(crate) fn is_token(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl Grants {
    pub(crate) fn set_idle(&self, idle: Duration) {
        *self.idle.lock() = idle.max(Duration::from_millis(1));
    }

    fn idle(&self) -> Duration {
        *self.idle.lock()
    }

    /// Mint a token for `uri`.
    pub(crate) fn mint(&self, uri: Url, mime: String) -> String {
        let token = new_token();
        self.grants.lock().insert(
            token.clone(),
            Grant {
                uri,
                mime,
                last_used: Instant::now(),
            },
        );
        token
    }

    /// The grant behind a live token. With `touch`, the use restarts its idle
    /// clock. An expired token is dropped on the way.
    pub(crate) fn get(&self, token: &str, touch: bool) -> Option<Grant> {
        let idle = self.idle();
        let mut grants = self.grants.lock();
        match grants.get_mut(token) {
            Some(g) if g.last_used.elapsed() < idle => {
                if touch {
                    g.last_used = Instant::now();
                }
                Some(g.clone())
            }
            Some(_) => {
                grants.remove(token);
                None
            }
            None => None,
        }
    }

    pub(crate) fn revoke(&self, token: &str) -> bool {
        self.grants.lock().remove(token).is_some()
    }

    pub(crate) fn len(&self) -> usize {
        self.grants.lock().len()
    }

    /// Drop expired tokens; returns how many.
    pub(crate) fn sweep(&self) -> usize {
        let idle = self.idle();
        let mut grants = self.grants.lock();
        let before = grants.len();
        grants.retain(|_, g| g.last_used.elapsed() < idle);
        before - grants.len()
    }
}
