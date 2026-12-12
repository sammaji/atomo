//! Tests: the planner, the engine against `MemFs` volumes (and a wrapper that
//! gates writes or hides capabilities), local disks, and a whole kernel.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use atomo_fs_memory::MemFs;
use atomo_vfs::{
    BatchSender, BoxFuture, Capabilities, ChangeSink, CopyOptions, DiskUsage, Entry, FileReader,
    FileWriter, Provider, TrashRecord, Url, Vfs, VfsResult, WatchGuard, WriteOptions,
};
use parking_lot::Mutex;
use serde_json::Value;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::{Job, JobState, OpKind, OpRequest, Ops, OpsConfig};

mod engine;
mod kernel;
mod planner;
mod scope;

pub(crate) type Events = Arc<Mutex<Vec<(String, Value)>>>;

pub(crate) struct Env {
    pub ops: Ops,
    pub vfs: Arc<Vfs>,
    /// `mem://`
    pub mem: MemFs,
    /// `mem2://`, a second provider (cross-provider transfers).
    pub mem2: MemFs,
    pub events: Events,
    pub settings: Arc<Mutex<HashMap<String, Value>>>,
}

impl Env {
    pub fn set(&self, key: &str, value: Value) {
        self.settings.lock().insert(key.into(), value);
    }

    pub fn topics(&self, topic: &str) -> Vec<Value> {
        self.events
            .lock()
            .iter()
            .filter(|(t, _)| t == topic)
            .map(|(_, v)| v.clone())
            .collect()
    }

    /// Reopen the engine on the same VFS and data directory (a restart).
    pub fn reopen(&self, dir: Option<PathBuf>) -> Ops {
        Ops::new(self.vfs.clone(), config(dir, &self.events, &self.settings)).unwrap()
    }
}

fn config(
    dir: Option<PathBuf>,
    events: &Events,
    settings: &Arc<Mutex<HashMap<String, Value>>>,
) -> OpsConfig {
    let (e, s) = (events.clone(), settings.clone());
    OpsConfig {
        data_dir: dir,
        settings: Arc::new(move |k| s.lock().get(k).cloned()),
        publish: Arc::new(move |t, v| e.lock().push((t.to_owned(), v))),
        context: Arc::new(|_, _| {}),
        hook_specs: None,
        runtime: tokio::runtime::Handle::current(),
    }
}

pub(crate) fn env() -> Env {
    env_with(None, |_| {})
}

pub(crate) fn env_with(dir: Option<PathBuf>, extra: impl FnOnce(&Vfs)) -> Env {
    let vfs = Arc::new(Vfs::new());
    let mem = MemFs::new();
    let mem2 = MemFs::with_scheme("mem2");
    vfs.register(Arc::new(mem.clone()));
    vfs.register(Arc::new(mem2.clone()));
    extra(&vfs);
    let events: Events = Default::default();
    let settings: Arc<Mutex<HashMap<String, Value>>> = Default::default();
    let ops = Ops::new(vfs.clone(), config(dir, &events, &settings)).unwrap();
    Env {
        ops,
        vfs,
        mem,
        mem2,
        events,
        settings,
    }
}

pub(crate) fn req(kind: OpKind, sources: &[&Url], target: Option<&Url>) -> OpRequest {
    OpRequest::new(
        kind,
        sources.iter().map(|u| u.to_string()).collect(),
        target.map(|t| t.to_string()),
    )
}

/// Wait for a job to finish.
pub(crate) async fn done(ops: &Ops, id: &str) -> Job {
    match tokio::time::timeout(std::time::Duration::from_secs(20), ops.wait(id)).await {
        Ok(job) => job.unwrap(),
        Err(_) => panic!("job did not finish: {:#?}", ops.job(id)),
    }
}

pub(crate) async fn completed(ops: &Ops, id: &str) -> Job {
    let job = done(ops, id).await;
    assert_eq!(job.state, JobState::Completed, "{job:#?}");
    job
}

pub(crate) fn text(fs: &MemFs, path: &str) -> String {
    String::from_utf8(
        fs.read_file(path)
            .unwrap_or_else(|| panic!("{path} missing")),
    )
    .unwrap()
}

/// A `MemFs` under another scheme whose writers wait for permits on a gate
/// (one permit per chunk), and which can hide its trash.
#[derive(Clone)]
pub(crate) struct TestFs {
    pub inner: MemFs,
    pub no_trash: bool,
    pub gate: Option<Arc<Semaphore>>,
    pub writes_waiting: Arc<AtomicUsize>,
}

impl TestFs {
    pub fn new(scheme: &'static str) -> Self {
        TestFs {
            inner: MemFs::with_scheme(scheme),
            no_trash: false,
            gate: None,
            writes_waiting: Default::default(),
        }
    }
}

struct GatedWriter {
    inner: Box<dyn FileWriter>,
    gate: Option<Arc<Semaphore>>,
    waiting: Arc<AtomicUsize>,
}

impl FileWriter for GatedWriter {
    fn write(&mut self, data: Vec<u8>) -> BoxFuture<'_, VfsResult<()>> {
        Box::pin(async move {
            if let Some(g) = &self.gate {
                self.waiting.fetch_add(1, Ordering::SeqCst);
                g.acquire().await.unwrap().forget();
                self.waiting.fetch_sub(1, Ordering::SeqCst);
            }
            self.inner.write(data).await
        })
    }

    fn commit(self: Box<Self>) -> BoxFuture<'static, VfsResult<Entry>> {
        self.inner.commit()
    }

    fn abort(self: Box<Self>) -> BoxFuture<'static, VfsResult<()>> {
        self.inner.abort()
    }
}

impl Provider for TestFs {
    fn scheme(&self) -> &'static str {
        Provider::scheme(&self.inner)
    }

    fn capabilities(&self) -> Capabilities {
        let c = Provider::capabilities(&self.inner);
        if self.no_trash {
            c.without(Capabilities::TRASH)
        } else {
            c
        }
    }

    fn list(&self, dir: &Url, tx: BatchSender, cancel: CancellationToken) {
        Provider::list(&self.inner, dir, tx, cancel)
    }

    fn stat<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Entry>> {
        Provider::stat(&self.inner, uri)
    }

    fn open_reader<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Box<dyn FileReader>>> {
        Provider::open_reader(&self.inner, uri)
    }

    fn open_writer<'a>(
        &'a self,
        uri: &'a Url,
        options: WriteOptions,
    ) -> BoxFuture<'a, VfsResult<Box<dyn FileWriter>>> {
        Box::pin(async move {
            let inner = Provider::open_writer(&self.inner, uri, options).await?;
            Ok(Box::new(GatedWriter {
                inner,
                gate: self.gate.clone(),
                waiting: self.writes_waiting.clone(),
            }) as Box<dyn FileWriter>)
        })
    }

    fn create_dir<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<Entry>> {
        Provider::create_dir(&self.inner, uri)
    }

    fn rename<'a>(
        &'a self,
        from: &'a Url,
        to: &'a Url,
        overwrite: bool,
    ) -> BoxFuture<'a, VfsResult<Entry>> {
        Provider::rename(&self.inner, from, to, overwrite)
    }

    fn delete<'a>(
        &'a self,
        uri: &'a Url,
        recursive: bool,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, VfsResult<()>> {
        Provider::delete(&self.inner, uri, recursive, cancel)
    }

    fn trash<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<TrashRecord>> {
        Provider::trash(&self.inner, uri)
    }

    fn restore<'a>(&'a self, record: &'a TrashRecord) -> BoxFuture<'a, VfsResult<Entry>> {
        Provider::restore(&self.inner, record)
    }

    fn copy<'a>(
        &'a self,
        from: &'a Url,
        to: &'a Url,
        options: CopyOptions,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, VfsResult<Entry>> {
        Provider::copy(&self.inner, from, to, options, cancel)
    }

    fn watch(&self, dir: &Url, sink: ChangeSink) -> VfsResult<WatchGuard> {
        Provider::watch(&self.inner, dir, sink)
    }

    fn disk_usage<'a>(&'a self, uri: &'a Url) -> BoxFuture<'a, VfsResult<DiskUsage>> {
        Provider::disk_usage(&self.inner, uri)
    }
}
