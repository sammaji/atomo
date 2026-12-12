//! The [`Thumbnails`] service: cache lookups, generator selection, the
//! scheduler driver and coalesced `thumbnails.ready` events.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use atomo_preview::{http, Served};
use atomo_protocol::EntryKind;
use atomo_types::{rank, Associations, ResourceInfo, Types};
use atomo_vfs::{Entry, Url, Vfs};
use parking_lot::{Mutex, RwLock};
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

use crate::cache::{self, bucket, edge, Thumb};
use crate::sched::{Job, Sched, Waiter};
use crate::SCHEME;
use crate::{thumb_url, GenInput, Generator, GeneratorSpec, ThumbError, ThumbResult, ThumbState};

#[derive(Debug, Clone)]
pub struct Config {
    pub memory_bytes: u64,
    /// `None` keeps everything in memory (tests, in-memory kernels).
    pub disk_dir: Option<std::path::PathBuf>,
    pub disk_max_bytes: u64,
    pub deadline: Duration,
    /// Global cap on running generations.
    pub max_concurrency: usize,
    /// Cap per non-local scheme (remote or virtual providers).
    pub remote_concurrency: usize,
    /// Schemes limited only by the global cap.
    pub local_schemes: Vec<String>,
    /// How long `thumbnails.ready` items are gathered before publishing.
    pub coalesce: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            memory_bytes: 64 << 20,
            disk_dir: None,
            disk_max_bytes: 512 << 20,
            deadline: Duration::from_secs(2),
            max_concurrency: std::thread::available_parallelism()
                .map_or(4, |n| n.get())
                .max(2),
            remote_concurrency: 2,
            local_schemes: vec!["file".into()],
            coalesce: Duration::from_millis(30),
        }
    }
}

type Publish = Arc<dyn Fn(Vec<ThumbResult>) + Send + Sync>;
/// Applicable generators, best first, each with its contribution's `maxSize`.
pub(crate) type Chosen = Vec<(Arc<dyn Generator>, Option<u64>)>;

/// A resolved request: the canonical URL, its VFS key and its entry.
type Stated = (Url, String, Entry);

struct Inner {
    vfs: Arc<Vfs>,
    types: Arc<Types>,
    config: Config,
    cache: cache::Cache,
    specs: RwLock<Arc<Vec<GeneratorSpec>>>,
    impls: RwLock<HashMap<String, Arc<dyn Generator>>>,
    sched: Mutex<Sched>,
    wake: Notify,
    ready: mpsc::UnboundedSender<ThumbResult>,
    nonce: AtomicU64,
}

/// The `atomo.thumbnails` service.
#[derive(Clone)]
pub struct Thumbnails {
    inner: Arc<Inner>,
}

enum Plan {
    Done(ThumbResult),
    Enqueue(Job),
}

impl Thumbnails {
    /// The service and its driver (scheduler + event coalescing), which the
    /// caller spawns: `ctx.spawn(driver)` ties it to the plugin's lifetime.
    pub fn new(
        vfs: Arc<Vfs>,
        types: Arc<Types>,
        config: Config,
        publish: impl Fn(Vec<ThumbResult>) + Send + Sync + 'static,
    ) -> (Thumbnails, impl Future<Output = ()> + Send + 'static) {
        let (tx, rx) = mpsc::unbounded_channel();
        let inner = Arc::new(Inner {
            cache: cache::Cache::new(
                config.memory_bytes,
                config.disk_dir.clone(),
                config.disk_max_bytes,
            ),
            vfs,
            types,
            config,
            specs: RwLock::new(Arc::new(Vec::new())),
            impls: RwLock::new(HashMap::new()),
            sched: Mutex::new(Sched::default()),
            wake: Notify::new(),
            ready: tx,
            nonce: AtomicU64::new(0),
        });
        let publish: Publish = Arc::new(publish);
        let window = inner.config.coalesce;
        let driver_inner = inner.clone();
        let driver = async move {
            let i = driver_inner.clone();
            // Count what is on disk (and trim it) once at start.
            let startup = tokio::task::spawn_blocking(move || {
                i.cache.evict_now();
            });
            tokio::join!(
                dispatch(driver_inner),
                coalesce(rx, window, publish),
                async {
                    let _ = startup.await;
                }
            );
        };
        (Thumbnails { inner }, driver)
    }

    /// Bind a native implementation to the contribution with its ID.
    pub fn register(&self, generator: Arc<dyn Generator>) {
        self.inner
            .impls
            .write()
            .insert(generator.id().to_owned(), generator);
    }

    /// Unbind a generator (its plugin deactivated). Its contribution stays
    /// in the specs until the registry changes, but no longer runs.
    pub fn unregister(&self, id: &str) {
        self.inner.impls.write().remove(id);
    }

    pub fn set_specs(&self, specs: Vec<GeneratorSpec>) {
        *self.inner.specs.write() = Arc::new(specs);
    }

    pub fn set_disk_max(&self, bytes: u64) {
        self.inner.cache.set_disk_max(bytes);
    }

    pub fn cache(&self) -> &cache::Cache {
        &self.inner.cache
    }

    /// The runnable generators for a resource, best first.
    pub fn generators_for(&self, uri: &Url, entry: &Entry) -> Vec<String> {
        self.inner
            .select(uri, entry)
            .iter()
            .map(|(g, _)| g.id().to_owned())
            .collect()
    }

    /// Thumbnails for `uris` at `size` CSS pixels × `scale`. Hits are `ready`
    /// with a URL; misses are queued (`pending`) and announced by
    /// `thumbnails.ready`; anything without an applicable generator, or that
    /// failed before at this version, is `none`.
    pub async fn request(
        &self,
        uris: Vec<String>,
        size: u32,
        scale: u32,
        priority: i32,
    ) -> Vec<ThumbResult> {
        let scale = scale.clamp(1, 3);
        let mut stats = tokio::task::JoinSet::new();
        for (i, uri) in uris.iter().enumerate() {
            let vfs = self.inner.vfs.clone();
            let uri = uri.clone();
            stats.spawn(async move {
                let stat = async {
                    let url = vfs.canonicalize(&uri).ok()?;
                    let key = vfs.key(url.as_str()).ok()?;
                    let entry = vfs.stat(&url).await.ok()?;
                    Some((url, key, entry))
                };
                (i, stat.await)
            });
        }
        let mut stated = vec![None; uris.len()];
        while let Some(Ok((i, s))) = stats.join_next().await {
            stated[i] = s;
        }
        let inner = self.inner.clone();
        let batch = {
            let mut s = self.inner.sched.lock();
            s.batches += 1;
            s.batches
        };
        // Later batches outrank earlier ones; within a batch, earlier rows win.
        let plans = tokio::task::spawn_blocking(move || {
            uris.into_iter()
                .zip(stated)
                .enumerate()
                .map(|(i, (uri, st))| {
                    let seq = (batch << 20) | (0xF_FFFF - (i as u64).min(0xF_FFFF));
                    inner.plan(uri, st, size, scale, priority, seq)
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();

        let mut out = Vec::with_capacity(plans.len());
        let mut queued = false;
        {
            let mut s = self.inner.sched.lock();
            for plan in plans {
                match plan {
                    Plan::Done(r) => out.push(r),
                    Plan::Enqueue(job) => {
                        let w = &job.waiters[0];
                        out.push(ThumbResult {
                            uri: w.uri.clone(),
                            size: w.size,
                            scale: w.scale,
                            state: ThumbState::Pending,
                            url: None,
                        });
                        s.enqueue(job);
                        queued = true;
                    }
                }
            }
        }
        if queued {
            self.inner.wake.notify_one();
        }
        out
    }

    /// Stop work for `uris` (rows scrolled away): queued requests are dropped,
    /// running generations aborted unless someone else still waits. Returns
    /// how many requests were withdrawn.
    pub fn cancel(&self, uris: &[String]) -> usize {
        let keys: Vec<String> = uris
            .iter()
            .filter_map(|u| self.inner.vfs.key(u).ok())
            .collect();
        self.inner.sched.lock().withdraw(&keys)
    }

    /// Queued plus running generations.
    pub fn backlog(&self) -> usize {
        let s = self.inner.sched.lock();
        s.queue.len() + s.running.len()
    }

    /// The encoded bytes and content type behind an `atomo-thumb` URL key.
    pub async fn bytes(&self, key: &str) -> Option<(Vec<u8>, &'static str)> {
        if !cache::is_key(key) {
            return None;
        }
        let inner = self.inner.clone();
        let key = key.to_owned();
        let t = tokio::task::spawn_blocking(move || inner.cache.get(&key))
            .await
            .ok()??;
        Some((t.bytes.clone(), t.content_type))
    }

    /// Serve a protocol request URL (either platform form). Thumbnails are
    /// small and immutable: no `Range`, cached forever.
    pub async fn handle(&self, request_uri: &str, head: bool) -> Served {
        let Some(path) = http::request_path(SCHEME, request_uri) else {
            return Served::error(404);
        };
        let Some(key) = path.first() else {
            return Served::error(404);
        };
        match self.bytes(key).await {
            Some((bytes, content_type)) => Served {
                status: 200,
                headers: vec![
                    ("Content-Type", content_type.to_owned()),
                    ("Content-Length", bytes.len().to_string()),
                    (
                        "Cache-Control",
                        "public, max-age=31536000, immutable".to_owned(),
                    ),
                    ("X-Content-Type-Options", "nosniff".to_owned()),
                ],
                body: if head { Vec::new() } else { bytes },
            },
            None => Served::error(404),
        }
    }
}

impl Inner {
    fn select(&self, url: &Url, entry: &Entry) -> Chosen {
        let specs = self.specs.read().clone();
        let impls = self.impls.read();
        let name = atomo_vfs::uri::file_name(url).unwrap_or_else(|| entry.name.to_string());
        let path = percent_encoding::percent_decode_str(url.path())
            .decode_utf8_lossy()
            .into_owned();
        let mime = self.types.detect(&name, false).mime;
        let info = ResourceInfo::new(&name, EntryKind::File)
            .scheme(url.scheme())
            .path(&path)
            .mime(&mime)
            .size(entry.size)
            .types(&self.types);
        rank(&specs, &info, &Associations::default())
            .into_iter()
            .filter(|r| r.candidate.max_size.is_none_or(|m| entry.size <= m))
            .filter_map(|r| {
                let g = impls.get(&r.candidate.id)?;
                Some((g.clone(), r.candidate.max_size))
            })
            .collect()
    }

    fn plan(
        &self,
        uri: String,
        stat: Option<Stated>,
        size: u32,
        scale: u32,
        priority: i32,
        seq: u64,
    ) -> Plan {
        let none = |uri: String| {
            Plan::Done(ThumbResult {
                uri,
                size,
                scale,
                state: ThumbState::None,
                url: None,
            })
        };
        let Some((url, uri_key, entry)) = stat else {
            return none(uri);
        };
        let is_file = entry.kind == EntryKind::File
            || (entry.kind == EntryKind::Symlink && !entry.link_to_dir);
        // Cloud placeholders would be downloaded just to draw a thumbnail.
        if !is_file || entry.placeholder {
            return none(uri);
        }
        let gens = self.select(&url, &entry);
        let Some((first, _)) = gens.first() else {
            return none(uri);
        };
        let bucket = bucket(size);
        let persist = entry.version != 0;
        // An unknown version can't be cached across requests: key it uniquely.
        let key = if persist {
            cache::thumb_key(
                &uri_key,
                entry.version,
                bucket,
                scale,
                first.id(),
                first.version(),
            )
        } else {
            let nonce = self.nonce.fetch_add(1, Ordering::Relaxed);
            let id = format!("{}#unversioned-{nonce}", first.id());
            cache::thumb_key(&uri_key, 0, bucket, scale, &id, first.version())
        };
        if persist && self.cache.contains(&key) {
            return Plan::Done(ThumbResult {
                uri,
                size,
                scale,
                state: ThumbState::Ready,
                url: Some(thumb_url(&key)),
            });
        }
        if self.cache.is_negative(&key) {
            return none(uri);
        }
        Plan::Enqueue(Job {
            key,
            uri: url,
            edge: edge(bucket, scale),
            persist,
            gens,
            priority,
            seq,
            waiters: vec![Waiter {
                uri,
                uri_key,
                size,
                scale,
            }],
            entry,
        })
    }

    fn next_job(&self) -> Option<(Job, CancellationToken)> {
        self.sched.lock().start_next(&self.config)
    }

    /// Tries the generators in rank order until one produces a thumbnail.
    async fn generate(&self, job: &Job) -> Result<Thumb, ThumbError> {
        let mut last = ThumbError::NotApplicable("no generator".into());
        for (g, max_input) in &job.gens {
            let input = GenInput {
                uri: job.uri.clone(),
                entry: job.entry.clone(),
                edge: job.edge,
                max_input: *max_input,
                vfs: self.vfs.clone(),
            };
            match g.generate(&input).await {
                Ok(t) => return Ok(t),
                Err(e @ (ThumbError::NotApplicable(_) | ThumbError::TooLarge)) => last = e,
                Err(e) => return Err(e),
            }
        }
        Err(last)
    }

    async fn run(self: Arc<Self>, job: Job, cancel: CancellationToken) {
        let result = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(ThumbError::Cancelled),
            r = tokio::time::timeout(self.config.deadline, self.generate(&job)) => {
                r.unwrap_or(Err(ThumbError::Timeout))
            }
        };
        let state = match result {
            Ok(thumb) => {
                let this = self.clone();
                let (key, persist) = (job.key.clone(), job.persist);
                let _ =
                    tokio::task::spawn_blocking(move || this.cache.put(&key, thumb, persist)).await;
                Some(ThumbState::Ready)
            }
            Err(ThumbError::Cancelled) => None,
            // Transient: remembered for this session only.
            Err(ThumbError::Timeout | ThumbError::Io(_)) => {
                self.cache.put_negative(&job.key, false);
                Some(ThumbState::None)
            }
            Err(_) => {
                let this = self.clone();
                let (key, persist) = (job.key.clone(), job.persist);
                let _ = tokio::task::spawn_blocking(move || this.cache.put_negative(&key, persist))
                    .await;
                Some(ThumbState::None)
            }
        };
        let waiters = self.sched.lock().finish(&job.key);
        self.wake.notify_one();
        let Some(state) = state else { return };
        let url = (state == ThumbState::Ready).then(|| thumb_url(&job.key));
        for w in waiters {
            let _ = self.ready.send(ThumbResult {
                uri: w.uri,
                size: w.size,
                scale: w.scale,
                state,
                url: url.clone(),
            });
        }
    }
}

async fn dispatch(inner: Arc<Inner>) {
    loop {
        while let Some((job, cancel)) = inner.next_job() {
            tokio::spawn(inner.clone().run(job, cancel));
        }
        inner.wake.notified().await;
    }
}

/// Gathers ready items for `window` after the first one, then publishes them as one event.
async fn coalesce(
    mut rx: mpsc::UnboundedReceiver<ThumbResult>,
    window: Duration,
    publish: Publish,
) {
    while let Some(first) = rx.recv().await {
        let mut items = vec![first];
        let deadline = tokio::time::sleep(window);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => break,
                m = rx.recv() => match m {
                    Some(m) => items.push(m),
                    None => break,
                },
            }
        }
        publish(items);
    }
}
