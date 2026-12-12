//! The provider half of a principal's scope: a task-local [`Confinement`]
//! that providers able to enforce it read while resolving paths.

use std::future::Future;
use std::sync::Arc;

use atomo_kernel::{Broker, Principal, Scope};
use url::Url;

use crate::rights::{Access, FsRights};

/// The physical half of a principal's scope, for providers.
pub trait Confinement: Send + Sync {
    /// Canonical directory (or file) URIs the provider may resolve paths
    /// beneath for `access`. Resolution starts from one of them and must not
    /// leave it through `..` or a symlink.
    fn roots(&self, access: Access) -> Vec<Url>;

    /// May a location reached by following a symlink be used for `access`?
    /// (The full broker check: grants and the denylist.)
    fn permits(&self, access: Access, uri: &Url) -> bool;

    /// Who is confined (for error messages).
    fn principal(&self) -> String;
}

tokio::task_local! {
    static CONFINED: Arc<dyn Confinement>;
}

/// The confinement of the current task, if any. Providers read it when a
/// call starts (before moving work to a blocking thread).
pub fn confinement() -> Option<Arc<dyn Confinement>> {
    CONFINED.try_with(|c| c.clone()).ok()
}

/// Run `fut` confined (every provider call inside it).
pub async fn confined<F: Future>(c: Arc<dyn Confinement>, fut: F) -> F::Output {
    CONFINED.scope(c, fut).await
}

/// Run `f` confined (for synchronous router calls such as `list`).
pub fn confined_sync<R>(c: Arc<dyn Confinement>, f: impl FnOnce() -> R) -> R {
    CONFINED.sync_scope(c, f)
}

pub(super) struct BrokerConfinement {
    broker: Broker,
    principal: Principal,
    rights: Arc<FsRights>,
}

impl BrokerConfinement {
    pub(super) fn new(broker: Broker, principal: Principal, rights: Arc<FsRights>) -> Self {
        BrokerConfinement {
            broker,
            principal,
            rights,
        }
    }
}

impl Confinement for BrokerConfinement {
    fn roots(&self, access: Access) -> Vec<Url> {
        let mut out: Vec<Url> = self
            .broker
            .scopes(&self.principal, access.right())
            .unwrap_or_else(|| vec![Scope::Any])
            .iter()
            .filter_map(|s| self.rights.scope_root(s))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    fn permits(&self, access: Access, uri: &Url) -> bool {
        self.broker
            .allows(&self.principal, access.right(), uri.as_str())
    }

    fn principal(&self) -> String {
        self.principal.to_string()
    }
}
