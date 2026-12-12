//! Principal-scoped VFS access: every call checked against the broker, and
//! providers confined to the granted roots.
//!
//! # Two layers
//!
//! 1. **The check.** [`ScopedVfs`] asks the broker for `fs.read`, `fs.write`
//!    or `fs.create` on the canonical URI before delegating to the router (a
//!    prompt, if the plugin declared an optional permission, then deny).
//! 2. **The confinement.** The check is lexical, so the call then runs with a
//!    task-local [`Confinement`]: providers that can enforce it (the local
//!    provider opens paths component by component from a granted root's
//!    directory handle, never following a symlink out of the grants) read it
//!    with [`confinement`]. That closes `..`, symlink escapes and the race
//!    between checking a path and using it.
//!
//! The user and core-tier plugins acting for themselves are unrestricted:
//! their `ScopedVfs` is the plain router. Platform services acting *for a
//! caller* (ops, search…) take the caller's principal from
//! `Invocation::caller` / `CallContext::caller` and use its scope, so a
//! plugin cannot borrow a service's broader rights.
//!
//! # Plugin API (the caller's scope)
//!
//! - `vfs.stat {uri}` → `VfsEntry`
//! - `vfs.list {uri, cursor?, limit?}` → `{entries: VfsEntry[], next?, done}`
//!   (pages of ≤ 5000; `cursor` is the `next` of the previous page)
//! - `vfs.read {uri, offset?, length?, encoding?}` → `{data?, text?, size,
//!   eof, version}`: a base64 chunk (≤ 1 MiB per call), or with
//!   `encoding: "utf8"` the whole file as text (≤ 8 MiB)
//! - `vfs.write {uri, text? | base64?, expectVersion?}` → `VfsEntry`: create
//!   or atomically replace (≤ 16 MiB); `conflict` if `expectVersion` no
//!   longer matches
//! - `vfs.diskUsage {uri, maxDepth?, minFraction?}` → `DiskUsageResult`,
//!   streaming `DiskUsageEvent`s (progress every ~100 ms) when subscribed
//!
//! They take URIs only, never raw paths (canonicalization refuses them).

use std::future::Future;
use std::sync::Arc;

use atomo_kernel::{Broker, CallContext, Decision, KernelError, Principal};
use tokio_util::sync::CancellationToken;

use crate::rights::FsRights;
use crate::{
    uri, BatchReceiver, CopyOptions, Entry, FileReader, TrashRecord, Vfs, VfsError, VfsResult,
    VfsWriter, WatchToken, WriteMode, WriteOptions,
};

mod api;
mod codec;
mod confinement;
mod usage;
mod versioned;

pub use crate::rights::Access;
pub(crate) use api::register_api;
pub use api::{LIST_PAGE_MAX, READ_MAX, TEXT_MAX, WRITE_MAX};
pub use codec::{base64, decode_base64};
use confinement::BrokerConfinement;
pub use confinement::{confined, confined_sync, confinement, Confinement};
pub use versioned::Expect;

fn denied(e: KernelError) -> VfsError {
    VfsError::PermissionDenied(e.message)
}

/// The VFS as one principal may use it ([`Vfs::scoped`]).
#[derive(Clone)]
pub struct ScopedVfs {
    vfs: Arc<Vfs>,
    broker: Broker,
    principal: Principal,
    /// `None` when unrestricted.
    confinement: Option<Arc<dyn Confinement>>,
}

impl Vfs {
    /// The VFS as `principal` may use it: checked against the broker and
    /// confined to its grants. Needs the rights `atomo.vfs` defines
    /// (`FsRights`); without them every untrusted call is denied.
    pub fn scoped(self: &Arc<Self>, broker: &Broker, principal: Principal) -> ScopedVfs {
        let confinement = (!broker.is_trusted(&principal)).then(|| {
            let rights = Arc::new(FsRights::new(self.clone(), Default::default()));
            Arc::new(BrokerConfinement::new(
                broker.clone(),
                principal.clone(),
                rights,
            )) as Arc<dyn Confinement>
        });
        ScopedVfs {
            vfs: self.clone(),
            broker: broker.clone(),
            principal,
            confinement,
        }
    }
}

impl ScopedVfs {
    pub fn principal(&self) -> &Principal {
        &self.principal
    }

    /// The router itself (for canonicalization and keys, which grant nothing).
    pub fn vfs(&self) -> &Arc<Vfs> {
        &self.vfs
    }

    /// The user and core plugins: nothing is checked.
    pub fn is_unrestricted(&self) -> bool {
        self.confinement.is_none()
    }

    /// The provider confinement for this principal (`None` = unrestricted).
    pub fn confinement(&self) -> Option<Arc<dyn Confinement>> {
        self.confinement.clone()
    }

    /// Run `fut` with this principal's provider confinement (e.g. a whole
    /// operations job), after checking its resources yourself.
    pub async fn confine<F: Future>(&self, fut: F) -> F::Output {
        match &self.confinement {
            Some(c) => confined(c.clone(), fut).await,
            None => fut.await,
        }
    }

    /// Check (prompting if the plugin may ask) `access` on `uris`.
    pub async fn authorize(&self, access: Access, uris: &[&str]) -> VfsResult<()> {
        if self.confinement.is_none() {
            return Ok(());
        }
        let uris: Vec<String> = uris
            .iter()
            .map(|u| uri::canonicalize(u).map(String::from))
            .collect::<VfsResult<_>>()?;
        self.broker
            .authorize(&self.principal, access.right(), &uris)
            .await
            .map(drop)
            .map_err(denied)
    }

    /// The synchronous check (no prompt) for synchronous calls.
    fn check_now(&self, access: Access, u: &str) -> VfsResult<()> {
        if self.confinement.is_none() {
            return Ok(());
        }
        let url = uri::canonicalize(u)?;
        match self
            .broker
            .check(&self.principal, access.right(), url.as_str())
        {
            Decision::Allow => Ok(()),
            Decision::Deny(why) => Err(VfsError::PermissionDenied(why)),
            Decision::Prompt => Err(VfsError::PermissionDenied(format!(
                "{} must ask for {url} first",
                self.principal
            ))),
        }
    }

    pub async fn stat(&self, u: impl AsRef<str>) -> VfsResult<Entry> {
        let u = u.as_ref();
        self.authorize(Access::Read, &[u]).await?;
        self.confine(self.vfs.stat(u)).await
    }

    pub async fn read_link(&self, u: impl AsRef<str>) -> VfsResult<String> {
        let u = u.as_ref();
        self.authorize(Access::Read, &[u]).await?;
        self.confine(self.vfs.read_link(u)).await
    }

    /// Children of `dir` in batches (checked without prompting).
    pub fn list(
        &self,
        dir: impl AsRef<str>,
        cancel: CancellationToken,
    ) -> VfsResult<BatchReceiver> {
        let dir = dir.as_ref();
        self.check_now(Access::Read, dir)?;
        match &self.confinement {
            Some(c) => confined_sync(c.clone(), || self.vfs.list(dir, cancel)),
            None => self.vfs.list(dir, cancel),
        }
    }

    pub async fn list_all(&self, dir: impl AsRef<str>) -> VfsResult<Vec<Entry>> {
        let dir = dir.as_ref();
        self.authorize(Access::Read, &[dir]).await?;
        self.confine(self.vfs.list_all(dir)).await
    }

    pub async fn open_reader(&self, u: impl AsRef<str>) -> VfsResult<Box<dyn FileReader>> {
        let u = u.as_ref();
        self.authorize(Access::Read, &[u]).await?;
        self.confine(self.vfs.open_reader(u)).await
    }

    pub async fn read(&self, u: impl AsRef<str>, offset: u64, len: usize) -> VfsResult<Vec<u8>> {
        let u = u.as_ref();
        self.authorize(Access::Read, &[u]).await?;
        self.confine(self.vfs.read(u, offset, len)).await
    }

    pub async fn read_to_end(&self, u: impl AsRef<str>, limit: usize) -> VfsResult<Vec<u8>> {
        let u = u.as_ref();
        self.authorize(Access::Read, &[u]).await?;
        self.confine(self.vfs.read_to_end(u, limit)).await
    }

    fn target_access(replace: bool) -> Access {
        if replace {
            Access::Write
        } else {
            Access::Create
        }
    }

    pub async fn open_writer(
        &self,
        u: impl AsRef<str>,
        options: WriteOptions,
    ) -> VfsResult<VfsWriter> {
        let u = u.as_ref();
        let access = Self::target_access(options.mode == WriteMode::Overwrite);
        self.authorize(access, &[u]).await?;
        self.confine(self.vfs.open_writer(u, options)).await
    }

    pub async fn write(
        &self,
        u: impl AsRef<str>,
        data: Vec<u8>,
        options: WriteOptions,
    ) -> VfsResult<Entry> {
        let mut w = self.open_writer(u, options).await?;
        w.write(data).await?;
        w.commit().await
    }

    pub async fn create_dir(&self, u: impl AsRef<str>) -> VfsResult<Entry> {
        let u = u.as_ref();
        self.authorize(Access::Create, &[u]).await?;
        self.confine(self.vfs.create_dir(u)).await
    }

    pub async fn rename(
        &self,
        from: impl AsRef<str>,
        to: impl AsRef<str>,
        overwrite: bool,
    ) -> VfsResult<Entry> {
        let (from, to) = (from.as_ref(), to.as_ref());
        self.authorize(Access::Write, &[from]).await?;
        self.authorize(Self::target_access(overwrite), &[to])
            .await?;
        self.confine(self.vfs.rename(from, to, overwrite)).await
    }

    pub async fn delete(
        &self,
        u: impl AsRef<str>,
        recursive: bool,
        cancel: &CancellationToken,
    ) -> VfsResult<()> {
        let u = u.as_ref();
        self.authorize(Access::Write, &[u]).await?;
        self.confine(self.vfs.delete(u, recursive, cancel)).await
    }

    pub async fn trash(&self, u: impl AsRef<str>) -> VfsResult<TrashRecord> {
        let u = u.as_ref();
        self.authorize(Access::Write, &[u]).await?;
        self.confine(self.vfs.trash(u)).await
    }

    pub async fn restore(&self, record: &TrashRecord) -> VfsResult<Entry> {
        self.authorize(Access::Create, &[&record.original]).await?;
        self.confine(self.vfs.restore(record)).await
    }

    pub async fn copy(
        &self,
        from: impl AsRef<str>,
        to: impl AsRef<str>,
        options: CopyOptions,
        cancel: &CancellationToken,
    ) -> VfsResult<Entry> {
        let (from, to) = (from.as_ref(), to.as_ref());
        self.authorize(Access::Read, &[from]).await?;
        self.authorize(Self::target_access(options.overwrite), &[to])
            .await?;
        self.confine(self.vfs.copy(from, to, options, cancel)).await
    }

    /// Watch a directory it may read (checked without prompting).
    pub fn watch(&self, dir: impl AsRef<str>) -> VfsResult<WatchToken> {
        let dir = dir.as_ref();
        self.check_now(Access::Read, dir)?;
        match &self.confinement {
            Some(c) => confined_sync(c.clone(), || self.vfs.watch(dir)),
            None => self.vfs.watch(dir),
        }
    }
}

/// The principal a protocol call acts for: the shell is the user.
pub fn caller_principal(call: &CallContext) -> Principal {
    Principal::from(&call.caller)
}

#[cfg(test)]
mod tests;
