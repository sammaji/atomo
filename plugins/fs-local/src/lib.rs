//! `atomo.fs-local`: the `file://` provider for the local disk.
//!
//! - **Writes** go to a hidden temp file in the target directory, are
//!   fsynced and renamed into place, so a crash never leaves a half-written
//!   file; create-new commits and non-overwriting renames use the platform's
//!   atomic no-replace rename so they never clobber.
//! - **Copies** are server-side (`std::fs::copy` clones on APFS and uses
//!   `copy_file_range` on Linux); directories are copied, cancellably, into a
//!   temp tree that is renamed into place.
//! - **Confined callers** (a plugin acting under its scope) go through
//!   [`confined`](mod@confined), which resolves paths from a granted root's
//!   directory handle so symlinks and swaps cannot escape the grants.
//!
//! # Known limits
//!
//! - Windows confinement is best-effort (canonicalize-and-compare, then
//!   path-based I/O, which leaves a window between the check and the use).
//! - Windows: long paths (`\\?\` prefixes) are untested; there is no stable
//!   file index, so versions hash size and times; free space is not
//!   implemented; symlinks are copied as their targets. Names that are not
//!   valid UTF-8 (Linux) are listed lossily and cannot be opened.
//! - A single huge-file copy on a volume without cloning is not cancellable
//!   mid-file; the operations engine streams such copies itself for progress.

mod confined;
mod io;
mod list;
mod meta;
mod trash;
#[cfg(unix)]
mod usage;
mod watch;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use atomo_kernel::{ActivationContext, KernelResult, NativePlugin};
use atomo_vfs::{
    blocking, Access, BatchSender, BoxFuture, Capabilities, ChangeSink, Confinement, CopyOptions,
    DiskUsage, Entry, FileReader, FileWriter, Provider, TrashRecord, Url, Vfs, VfsError, VfsResult,
    WatchGuard, WriteOptions,
};
use tokio_util::sync::CancellationToken;

use confined::FinalLink;

/// The `file://` provider.
#[derive(Default)]
pub struct LocalProvider {
    watching: Arc<watch::Watching>,
}

impl LocalProvider {
    pub fn new() -> Self {
        Self::default()
    }
}

const BASE_CAPS: Capabilities = Capabilities::WRITE
    .union(Capabilities::RENAME)
    .union(Capabilities::SERVER_SIDE_COPY)
    .union(Capabilities::WATCH)
    .union(Capabilities::RANDOM_ACCESS)
    .union(Capabilities::TRASH)
    .union(Capabilities::SYMLINKS);

#[cfg(unix)]
const OS_CAPS: Capabilities = Capabilities::POSIX_PERMISSIONS.union(Capabilities::DISK_USAGE);
#[cfg(not(unix))]
const OS_CAPS: Capabilities = Capabilities::NONE;

/// Run `f(confinement, path)` on a blocking thread when the call is confined.
fn confined_path<T: Send + 'static>(
    uri: &Url,
    f: impl FnOnce(&dyn Confinement, PathBuf, Url) -> VfsResult<T> + Send + 'static,
) -> Option<BoxFuture<'static, VfsResult<T>>> {
    let c = atomo_vfs::confinement()?;
    Some(on_path(uri, move |p, u| f(&*c, p, u)))
}

/// Run `f(path)` on a blocking thread.
fn on_path<T: Send + 'static>(
    uri: &Url,
    f: impl FnOnce(PathBuf, Url) -> VfsResult<T> + Send + 'static,
) -> BoxFuture<'static, VfsResult<T>> {
    let uri = uri.clone();
    Box::pin(async move {
        let path = meta::to_path(&uri)?;
        blocking(move || f(path, uri)).await
    })
}

impl Provider for LocalProvider {
    fn scheme(&self) -> &'static str {
        "file"
    }

    fn capabilities(&self) -> Capabilities {
        let ci = if cfg!(any(target_os = "macos", windows)) {
            Capabilities::CASE_INSENSITIVE
        } else {
            Capabilities::NONE
        };
        BASE_CAPS | OS_CAPS | ci
    }

    fn volume_capabilities(&self, uri: &Url) -> Capabilities {
        // Confined callers stream copies through confined readers and writers.
        let base = if atomo_vfs::confinement().is_some() {
            (BASE_CAPS | OS_CAPS).without(Capabilities::SERVER_SIDE_COPY)
        } else {
            BASE_CAPS | OS_CAPS
        };
        match meta::to_path(uri) {
            Ok(p) if meta::case_insensitive(&p) => base | Capabilities::CASE_INSENSITIVE,
            Ok(_) => base,
            Err(_) => self.capabilities(),
        }
    }

    fn list(&self, dir: &Url, tx: BatchSender, cancel: CancellationToken) {
        let path = meta::to_path(dir);
        let uri = dir.clone();
        let confined = atomo_vfs::confinement();
        tokio::task::spawn_blocking(move || {
            let result = path.and_then(|p| match &confined {
                Some(c) => confined::list(&**c, &p, &uri, &tx, &cancel),
                None => list::list_dir(&p, &uri, &tx, &cancel),
            });
            if let Err(e) = result {
                let _ = tx.blocking_send(Err(e));
            }
        });
    }

    fn stat<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Entry>> {
        if let Some(f) = confined_path(uri, |c, p, u| confined::stat(c, &p, &u)) {
            return f;
        }
        on_path(uri, |p, u| meta::stat_path(&p, &u))
    }

    fn read_link<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<String>> {
        if let Some(f) = confined_path(uri, |c, p, u| confined::read_link(c, &p, &u)) {
            return f;
        }
        on_path(uri, |p, u| {
            fs::read_link(&p)
                .map(|t| t.to_string_lossy().into_owned())
                .map_err(|e| VfsError::from_io(e, &u))
        })
    }

    fn open_reader<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Box<dyn FileReader>>> {
        if let Some(f) = confined_path(uri, |c, p, u| {
            Ok(Box::new(confined::open_reader(c, &p, &u)?) as Box<dyn FileReader>)
        }) {
            return f;
        }
        on_path(uri, |p, u| {
            Ok(Box::new(io::LocalReader::open(&p, &u)?) as Box<dyn FileReader>)
        })
    }

    fn open_writer<'a>(
        &'a self,
        uri: &'a Url,
        options: WriteOptions,
    ) -> BoxFuture<'a, VfsResult<Box<dyn FileWriter>>> {
        if let Some(f) = confined_path(uri, move |c, p, u| {
            confined::open_writer(c, &p, &u, options.mode)
        }) {
            return f;
        }
        on_path(uri, move |p, u| {
            Ok(Box::new(io::LocalWriter::open(&p, &u, options.mode)?) as Box<dyn FileWriter>)
        })
    }

    fn create_dir<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Entry>> {
        if let Some(f) = confined_path(uri, |c, p, u| confined::create_dir(c, &p, &u)) {
            return f;
        }
        on_path(uri, |p, u| {
            io::check_parent(&p, &u)?;
            fs::create_dir(&p).map_err(|e| VfsError::from_io(e, &u))?;
            meta::stat_path(&p, &u)
        })
    }

    fn rename<'a>(
        &'a self,
        from: &'a Url,
        to: &'a Url,
        overwrite: bool,
    ) -> BoxFuture<'a, VfsResult<Entry>> {
        let to = to.clone();
        if let Some(c) = atomo_vfs::confinement() {
            return on_path(from, move |from_path, _| {
                let to_path = meta::to_path(&to)?;
                confined::rename(&*c, &from_path, &to_path, overwrite, &to)
            });
        }
        on_path(from, move |from_path, from_uri| {
            let to_path = meta::to_path(&to)?;
            if fs::symlink_metadata(&from_path).is_err() {
                return Err(VfsError::NotFound(from_uri.to_string()));
            }
            io::rename(&from_path, &to_path, overwrite, &to)?;
            meta::stat_path(&to_path, &to)
        })
    }

    fn delete<'a>(
        &'a self,
        uri: &'a Url,
        recursive: bool,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, VfsResult<()>> {
        let cancel = cancel.clone();
        if let Some(c) = atomo_vfs::confinement() {
            return on_path(uri, move |p, u| {
                confined::delete(&*c, &p, recursive, &cancel, &u)
            });
        }
        on_path(uri, move |p, u| io::delete(&p, recursive, &cancel, &u))
    }

    fn trash<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<TrashRecord>> {
        let confined = atomo_vfs::confinement();
        on_path(uri, move |p, u| {
            // Confined: trash what the grants resolve to, by its real path.
            let p = match &confined {
                Some(c) => confined::real_path(&**c, Access::Write, &p, FinalLink::NoFollow)?,
                None => p,
            };
            let token = trash::trash(&p)?;
            Ok(TrashRecord {
                original: u.to_string(),
                token,
                trashed_ms: meta::ms(Ok(SystemTime::now())),
            })
        })
    }

    fn restore<'a>(&'a self, record: &'a TrashRecord) -> BoxFuture<'a, VfsResult<Entry>> {
        let record = record.clone();
        Box::pin(async move {
            let uri = atomo_vfs::uri::canonicalize(&record.original)?;
            let confined = atomo_vfs::confinement();
            on_path(&uri, move |p, u| {
                if let Some(c) = &confined {
                    let real = confined::real_path(&**c, Access::Create, &p, FinalLink::NoFollow)?;
                    trash::restore(&record.token, &real)?;
                    return meta::stat_path(&real, &u);
                }
                trash::restore(&record.token, &p)?;
                meta::stat_path(&p, &u)
            })
            .await
        })
    }

    fn copy<'a>(
        &'a self,
        from: &'a Url,
        to: &'a Url,
        options: CopyOptions,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, VfsResult<Entry>> {
        let (to, cancel) = (to.clone(), cancel.clone());
        if atomo_vfs::confinement().is_some() {
            return Box::pin(std::future::ready(Err(VfsError::unsupported(
                "server-side copy for a confined caller (stream the copy instead)",
            ))));
        }
        on_path(from, move |from_path, from_uri| {
            let to_path = meta::to_path(&to)?;
            if fs::symlink_metadata(&from_path).is_err() {
                return Err(VfsError::NotFound(from_uri.to_string()));
            }
            io::copy(&from_path, &to_path, options, &cancel, &to)?;
            meta::stat_path(&to_path, &to)
        })
    }

    fn watch(&self, dir: &Url, sink: ChangeSink) -> VfsResult<WatchGuard> {
        let path = meta::to_path(dir)?;
        let path = match atomo_vfs::confinement() {
            Some(c) => confined::watch_path(&*c, &path)?,
            None => path,
        };
        self.watching.watch(path, dir, sink)
    }

    #[cfg(unix)]
    fn usage<'a>(
        &'a self,
        root: &'a Url,
        scan: atomo_vfs::UsageScan,
    ) -> BoxFuture<'a, VfsResult<atomo_vfs::UsageTree>> {
        let confined = atomo_vfs::confinement();
        on_path(root, move |p, u| {
            usage::scan(confined.as_deref(), &p, &u, &scan)
        })
    }

    fn disk_usage<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<DiskUsage>> {
        let confined = atomo_vfs::confinement();
        on_path(uri, move |p, u| {
            if let Some(c) = &confined {
                confined::real_path(&**c, Access::Read, &p, FinalLink::Follow)?;
            }
            meta::disk_usage(&p).map_err(|e| VfsError::from_io(e, &u))
        })
    }
}

pub struct FsLocalPlugin;

impl NativePlugin for FsLocalPlugin {
    fn manifest(&self) -> &'static str {
        include_str!("../atomo-plugin.json")
    }

    fn activate(&self, ctx: &mut ActivationContext<'_>) -> KernelResult<()> {
        ctx.service::<Vfs>()?
            .register(Arc::new(LocalProvider::new()));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
