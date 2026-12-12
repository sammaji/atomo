//! Jobs act with the *caller's* grants, never with `atomo.ops`'s own.
//!
//! `atomo.ops` is a core-tier platform plugin: on its own behalf it could
//! touch anything, so acting for a plugin with its own authority would make
//! it a confused deputy. When a plugin principal asks for an operation (a command
//! executed by a plugin, delegated resources, a plugin half calling through a
//! bridge), the job is scoped to that principal:
//!
//! 1. **Admission** (synchronous, when the job is submitted): the request's
//!    top-level resources must be covered (`fs.read` for copy sources,
//!    `fs.write` for what is moved, renamed, trashed or deleted, `fs.create`
//!    for the target), and the principal's intent grants on them are retained
//!    for the job's lifetime, so a job outlives the invocation that started
//!    it without widening anything.
//! 2. **The plan** is checked step by step once expanded (a recursive copy
//!    must not reach a denylisted child), prompting where the plugin may ask.
//! 3. **Apply** runs inside the principal's provider confinement, so the
//!    local provider resolves every path from a granted root's handle.
//!
//! The user and core plugins are unrestricted ([`JobAccess::scope`]
//! returns `None`). Without a [`JobAccess`] (tests, tools) nothing is scoped.

use std::any::Any;
use std::sync::Arc;

use atomo_kernel::{Binding, Broker, ErrorCode, KernelError, KernelResult, Principal};
use atomo_vfs::{Access, ScopedVfs, Vfs};

use crate::model::{Action, OpKind, OpRequest, Plan};

pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;
/// Keeps the grants an admitted job relies on alive until dropped.
pub type Guard = Box<dyn Any + Send + Sync>;

/// Decides how a principal's jobs are scoped.
pub trait JobAccess: Send + Sync + 'static {
    /// `None`: unrestricted.
    fn scope(&self, principal: &str) -> Option<Arc<dyn JobScope>>;
}

/// One restricted principal's view, for one job.
pub trait JobScope: Send + Sync {
    /// Check these accesses now, without prompting, and keep the grants
    /// covering them alive until the guard drops.
    fn admit(&self, job_id: &str, items: &[(Access, String)]) -> KernelResult<Guard>;
    /// Check these accesses (prompting if the plugin may ask).
    fn check<'a>(&'a self, items: Vec<(Access, String)>) -> BoxFuture<'a, KernelResult<()>>;
    /// Run `fut` with the principal's provider confinement.
    fn confine<'a>(&'a self, fut: BoxFuture<'a, ()>) -> BoxFuture<'a, ()>;
}

/// What a request touches at the top level.
pub fn request_items(r: &OpRequest) -> Vec<(Access, String)> {
    let source_access = match r.kind {
        OpKind::Copy => Access::Read,
        _ => Access::Write,
    };
    let mut items: Vec<(Access, String)> = r
        .sources
        .iter()
        .map(|s| (source_access, s.clone()))
        .collect();
    if let Some(t) = &r.target {
        items.push((Access::Create, t.clone()));
    }
    items
}

/// What a plan's steps touch.
pub fn plan_items(plan: &Plan) -> Vec<(Access, String)> {
    let mut items = Vec::new();
    for step in &plan.steps {
        match &step.action {
            Action::CreateDir { uri, .. } | Action::CreateFile { uri, .. } => {
                items.push((Access::Create, uri.clone()))
            }
            Action::Copy { from, to, .. } => {
                items.push((Access::Read, from.clone()));
                items.push((Access::Create, to.clone()));
            }
            Action::Move { from, to, .. } => {
                items.push((Access::Write, from.clone()));
                items.push((Access::Create, to.clone()));
            }
            Action::Trash { uri }
            | Action::Delete { uri, .. }
            | Action::RemoveDirIfEmpty { uri }
            | Action::RestoreBackup { uri, .. } => items.push((Access::Write, uri.clone())),
            Action::Restore { record } => items.push((Access::Create, record.original.clone())),
        }
    }
    items.sort_by(|a, b| a.1.cmp(&b.1));
    items.dedup();
    items
}

/// The broker-backed [`JobAccess`] the plugin installs.
pub struct BrokerAccess {
    pub vfs: Arc<Vfs>,
    pub broker: Broker,
}

impl JobAccess for BrokerAccess {
    fn scope(&self, principal: &str) -> Option<Arc<dyn JobScope>> {
        let scoped = self.vfs.scoped(&self.broker, Principal::parse(principal));
        (!scoped.is_unrestricted()).then(|| {
            Arc::new(BrokerScope {
                scoped,
                broker: self.broker.clone(),
            }) as Arc<dyn JobScope>
        })
    }
}

struct BrokerScope {
    scoped: ScopedVfs,
    broker: Broker,
}

impl JobScope for BrokerScope {
    fn admit(&self, job_id: &str, items: &[(Access, String)]) -> KernelResult<Guard> {
        let mut leases = Vec::new();
        for (access, uri) in items {
            let uri = self.scoped.vfs().canonicalize(uri)?.to_string();
            leases.push(self.broker.retain(
                self.scoped.principal(),
                &[access.right()],
                &[uri],
                Binding::Job(job_id.to_owned()),
            )?);
        }
        Ok(Box::new(leases))
    }

    fn check<'a>(&'a self, items: Vec<(Access, String)>) -> BoxFuture<'a, KernelResult<()>> {
        Box::pin(async move {
            // One authorization (at most one prompt) per kind of access.
            for access in [Access::Read, Access::Create, Access::Write] {
                let uris: Vec<&str> = items
                    .iter()
                    .filter(|(a, _)| *a == access)
                    .map(|(_, u)| u.as_str())
                    .collect();
                if !uris.is_empty() {
                    self.scoped
                        .authorize(access, &uris)
                        .await
                        .map_err(|e| KernelError::new(ErrorCode::Forbidden, e.to_string()))?;
                }
            }
            Ok(())
        })
    }

    fn confine<'a>(&'a self, fut: BoxFuture<'a, ()>) -> BoxFuture<'a, ()> {
        Box::pin(self.scoped.confine(fut))
    }
}
