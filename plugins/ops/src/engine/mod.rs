//! The [`Ops`] service: every operation runs as a job that plans, runs the
//! `willApply` hooks, waits for confirmation if needed, applies, journals and
//! pushes an undo record.
//!
//! A job is a tokio task driving one state machine ([`JobState`]):
//! `planning` → (`needsResolution`) → hooks → (`needsConfirmation`) →
//! `queued` (a per-device slot) → `running` (⇄ `paused`, `waitingForDecision`)
//! → `completed` | `failed` | `cancelled`. Control calls (`resolve`,
//! `confirm`, `pause`, decisions) change the job's shared state and wake it.

mod apply;
mod drive;
mod effect;
mod finish;
mod job;
mod limits;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use atomo_kernel::{KernelError, KernelResult};
use atomo_vfs::{Vfs, VfsError};
use parking_lot::{Mutex, RwLock};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::access::{self, JobAccess, JobScope};
use crate::backup::Backups;
use crate::hooks::{HookSpec, Hooks, OpHook, HOOKS_POINT};
use crate::journal::{now_ms, Journal, Stack};
use crate::model::{
    ActivityEntry, Clipboard, ClipboardMode, ConflictPolicy, ErrorDecision, InterruptedJob, Job,
    JobState, OpKind, OpRequest, Origin, Plan, Resolutions, UndoStack,
};
use crate::planner::Template;
use crate::protect::{protected_spec, ProtectedFolders};
use crate::settings::{Settings, SettingsFn};

use job::JobCell;
use limits::RateLimiter;

/// `ops.jobUpdated` is published at most this often per job.
const PUBLISH_INTERVAL: Duration = Duration::from_millis(100);
/// Finished jobs kept for `jobs.list` / `jobs.get`.
const FINISHED_KEPT: usize = 100;
/// Dry-run plans kept for `ops.apply`.
const PLANS_KEPT: usize = 32;

/// Event or context-key sink: `(name, value)`.
pub type PublishFn = Arc<dyn Fn(&str, Value) + Send + Sync>;
/// The declared `atomo.ops/hooks` contributions.
pub type HookSpecsFn = Arc<dyn Fn() -> Vec<HookSpec> + Send + Sync>;

/// How to build an [`Ops`] engine (the plugin wires these to the kernel).
#[derive(Clone)]
pub struct OpsConfig {
    /// `journal.db` and the backup store live here; `None` keeps both in memory.
    pub data_dir: Option<PathBuf>,
    /// Setting lookup (`ops.*`); missing keys use the defaults.
    pub settings: SettingsFn,
    /// Event sink: `(topic, payload)`.
    pub publish: PublishFn,
    /// Context-key sink: `(key, value)` (`canUndo`, `canRedo`, `clipboard`).
    pub context: PublishFn,
    /// Declared `atomo.ops/hooks` contributions (re-read on registration).
    pub hook_specs: Option<HookSpecsFn>,
    pub runtime: Handle,
}

/// The `atomo.ops` service (`ctx.service::<Ops>()`). Cheap to clone.
#[derive(Clone)]
pub struct Ops(Arc<Engine>);

/// A dry-run plan kept so `ops.apply` can start it later.
struct StoredPlan {
    id: String,
    request: OpRequest,
    resolutions: Resolutions,
}

pub(crate) struct Engine {
    vfs: Arc<Vfs>,
    access: RwLock<Option<Arc<dyn JobAccess>>>,
    journal: Journal,
    backups: Backups,
    hooks: Hooks,
    hook_specs: Option<HookSpecsFn>,
    settings: Settings,
    publish: PublishFn,
    context: PublishFn,
    rt: Handle,
    jobs: Mutex<BTreeMap<String, Arc<JobCell>>>,
    plans: Mutex<VecDeque<StoredPlan>>,
    /// One semaphore per device (scheme + authority).
    slots: Mutex<HashMap<String, Arc<Semaphore>>>,
    rate: RateLimiter,
    clipboard: Mutex<Option<Clipboard>>,
    templates: RwLock<HashMap<String, Template>>,
    counter: AtomicU64,
    shutdown: CancellationToken,
}

fn cancelled() -> KernelError {
    VfsError::Cancelled.into()
}

fn is_cancelled(e: &KernelError) -> bool {
    e.code == "cancelled"
}

impl Ops {
    pub fn new(vfs: Arc<Vfs>, config: OpsConfig) -> KernelResult<Ops> {
        let journal = Journal::open(config.data_dir.as_deref())?;
        let backups = Backups::new(
            config.data_dir.as_ref().map(|d| d.join("backups")),
            journal.clone(),
        );
        let settings = Settings::new(config.settings);
        let engine = Arc::new(Engine {
            vfs,
            access: RwLock::new(None),
            backups,
            journal,
            hooks: Hooks::default(),
            hook_specs: config.hook_specs,
            settings: settings.clone(),
            publish: config.publish,
            context: config.context,
            rt: config.runtime.clone(),
            jobs: Default::default(),
            plans: Default::default(),
            slots: Default::default(),
            rate: RateLimiter::default(),
            clipboard: Default::default(),
            templates: Default::default(),
            counter: AtomicU64::new(0),
            shutdown: CancellationToken::new(),
        });
        engine
            .hooks
            .register(protected_spec(), Arc::new(ProtectedFolders { settings }));
        config
            .runtime
            .spawn(ticker(Arc::downgrade(&engine), engine.shutdown.clone()));
        let ops = Ops(engine);
        ops.0.undo_changed();
        Ok(ops)
    }

    pub fn vfs(&self) -> &Arc<Vfs> {
        &self.0.vfs
    }

    /// Scope jobs of restricted principals with `access` (the plugin
    /// installs the broker-backed one; see [`crate::access`]).
    pub fn set_access(&self, access: Arc<dyn JobAccess>) {
        *self.0.access.write() = Some(access);
    }

    /// Plan without applying (a dry run, e.g. bulk rename's preview). The
    /// plan can be applied later with [`Ops::apply`].
    pub async fn plan(&self, request: OpRequest, resolutions: Resolutions) -> KernelResult<Plan> {
        self.plan_as(request, resolutions, &Origin::user()).await
    }

    /// [`Ops::plan`] for `origin`: a restricted principal's dry run reads
    /// only what it may read, since a plan reveals names and sizes.
    pub async fn plan_as(
        &self,
        request: OpRequest,
        resolutions: Resolutions,
        origin: &Origin,
    ) -> KernelResult<Plan> {
        let id = self.0.next_id("p");
        let cancel = CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        let plan = match self.0.scope_for(origin) {
            None => {
                self.0
                    .make_plan(&request, &resolutions, &cancel, id.clone(), &|_| {})
                    .await?
            }
            Some(scope) => {
                let _lease = scope.admit(&id, &access::request_items(&request))?;
                let mut out = None;
                let run = async {
                    out = Some(
                        self.0
                            .make_plan(&request, &resolutions, &cancel, id.clone(), &|_| {})
                            .await,
                    );
                };
                scope.confine(Box::pin(run)).await;
                let plan = out.expect("the confined planner ran to completion")?;
                scope.check(access::plan_items(&plan)).await?;
                plan
            }
        };
        let mut plans = self.0.plans.lock();
        plans.push_back(StoredPlan {
            id,
            request,
            resolutions,
        });
        while plans.len() > PLANS_KEPT {
            plans.pop_front();
        }
        Ok(plan)
    }

    /// Start a job for `request`. Returns its ID immediately; the job plans,
    /// may wait for resolutions or confirmation, then applies.
    pub fn submit(&self, request: OpRequest, origin: Origin) -> KernelResult<String> {
        self.0
            .clone()
            .submit(request, origin, Resolutions::default(), false)
    }

    /// Apply a plan with conflict resolutions: continues the job waiting on
    /// it, or starts a job from a dry-run plan (re-planned, with `origin`).
    pub fn apply(
        &self,
        plan_id: &str,
        resolutions: Resolutions,
        origin: Origin,
    ) -> KernelResult<String> {
        let waiting = self
            .0
            .jobs
            .lock()
            .values()
            .find(|j| {
                let s = j.st.lock();
                s.snap.plan_id.as_deref() == Some(plan_id) && !s.snap.state.is_finished()
            })
            .cloned();
        if let Some(job) = waiting {
            job.update(|s| {
                s.resolutions.merge(resolutions);
                s.resolved = true;
            });
            job.wake.notify_one();
            return Ok(job.id.clone());
        }
        let stored = {
            let mut plans = self.0.plans.lock();
            let i = plans.iter().position(|p| p.id == plan_id);
            i.and_then(|i| plans.remove(i))
        };
        let Some(mut stored) = stored else {
            return Err(KernelError::not_found(format!(
                "plan {plan_id} has expired or was already applied"
            )));
        };
        stored.resolutions.merge(resolutions);
        self.0
            .clone()
            .submit(stored.request, origin, stored.resolutions, false)
    }

    /// Wait for a job to finish; its final snapshot.
    pub async fn wait(&self, job_id: &str) -> KernelResult<Job> {
        let job = self.0.cell(job_id)?;
        let mut rx = job.done.subscribe();
        while !*rx.borrow_and_update() {
            if rx.changed().await.is_err() {
                break;
            }
        }
        Ok(job.snapshot())
    }

    /// Wait until a job reaches a state accepted by `pred` (or finishes).
    pub async fn wait_until(
        &self,
        job_id: &str,
        pred: impl Fn(JobState) -> bool,
    ) -> KernelResult<Job> {
        let job = self.0.cell(job_id)?;
        let mut rx = job.states.subscribe();
        loop {
            let state = *rx.borrow_and_update();
            if pred(state) || state.is_finished() {
                return Ok(job.snapshot());
            }
            if rx.changed().await.is_err() {
                return Ok(job.snapshot());
            }
        }
    }

    /// Wait until a job reaches `state` (or finishes).
    pub async fn wait_for(&self, job_id: &str, state: JobState) -> KernelResult<Job> {
        self.wait_until(job_id, |s| s == state).await
    }

    /// Wait until a job finishes or needs the user (resolution, confirmation,
    /// a decision).
    pub async fn settle(&self, job_id: &str) -> KernelResult<Job> {
        self.wait_until(job_id, |s| {
            matches!(
                s,
                JobState::NeedsResolution
                    | JobState::NeedsConfirmation
                    | JobState::WaitingForDecision
            )
        })
        .await
    }

    pub fn job(&self, job_id: &str) -> Option<Job> {
        self.0.jobs.lock().get(job_id).map(|j| j.snapshot())
    }

    /// All known jobs, newest first (active ones and the last finished).
    pub fn jobs(&self) -> Vec<Job> {
        self.0
            .jobs
            .lock()
            .values()
            .rev()
            .map(|j| j.snapshot())
            .collect()
    }

    pub fn pause(&self, job_id: &str) -> KernelResult<()> {
        let job = self.0.cell(job_id)?;
        job.update(|s| s.paused = true);
        job.wake.notify_one();
        Ok(())
    }

    pub fn resume(&self, job_id: &str) -> KernelResult<()> {
        let job = self.0.cell(job_id)?;
        job.update(|s| s.paused = false);
        job.wake.notify_one();
        Ok(())
    }

    pub fn cancel(&self, job_id: &str) -> KernelResult<()> {
        self.0.cell(job_id)?.cancel.cancel();
        Ok(())
    }

    /// Release a job waiting in `needsConfirmation`. Only a trusted user
    /// gesture can (the shell's confirm button).
    pub fn confirm(&self, job_id: &str, origin: &Origin) -> KernelResult<()> {
        if !origin.trusted_gesture {
            return Err(KernelError::new(
                "forbidden",
                "only a user gesture in the shell can confirm an operation",
            ));
        }
        let job = self.0.cell(job_id)?;
        let state = job.state();
        if state != JobState::NeedsConfirmation {
            return Err(KernelError::new(
                "invalidState",
                format!(
                    "job {job_id} is not waiting for confirmation (it is {})",
                    state.name()
                ),
            ));
        }
        job.update(|s| s.confirmed = true);
        job.wake.notify_one();
        Ok(())
    }

    /// Decide about the failed item a job waits on. `apply_to_all` repeats
    /// the decision for later failures of this job.
    pub fn resolve(
        &self,
        job_id: &str,
        item_id: u32,
        decision: ErrorDecision,
        apply_to_all: bool,
    ) -> KernelResult<()> {
        let job = self.0.cell(job_id)?;
        let mut waiting = false;
        job.update(|s| {
            if s.snap
                .pending_error
                .as_ref()
                .is_some_and(|e| e.item_id == item_id)
            {
                s.decision = Some(decision);
                if apply_to_all && decision != ErrorDecision::Retry {
                    s.sticky_decision = Some(decision);
                }
                waiting = true;
            }
        });
        if !waiting {
            return Err(KernelError::new(
                "invalidState",
                format!("job {job_id} is not waiting for a decision on item {item_id}"),
            ));
        }
        job.wake.notify_one();
        Ok(())
    }

    /// Undo the most recent operation (as a job). `nothingToUndo` if empty.
    pub fn undo(&self, origin: Origin) -> KernelResult<String> {
        self.0.clone().run_record(Stack::Undo, origin)
    }

    /// Redo the most recently undone operation. `nothingToRedo` if empty.
    pub fn redo(&self, origin: Origin) -> KernelResult<String> {
        self.0.clone().run_record(Stack::Redo, origin)
    }

    pub fn undo_stack(&self) -> KernelResult<UndoStack> {
        Ok(UndoStack {
            undo: self.0.journal.list(Stack::Undo)?,
            redo: self.0.journal.list(Stack::Redo)?,
        })
    }

    /// The activity log, newest first.
    pub fn activity(&self, limit: u32) -> KernelResult<Vec<ActivityEntry>> {
        self.0.journal.activity(limit)
    }

    /// Jobs found unfinished at startup (the app quit or crashed mid-job).
    pub fn interrupted(&self) -> KernelResult<Vec<InterruptedJob>> {
        self.0.journal.interrupted()
    }

    pub fn dismiss_interrupted(&self, job_id: &str) -> KernelResult<bool> {
        self.0.journal.dismiss_interrupted(job_id)
    }

    pub fn clipboard(&self) -> Option<Clipboard> {
        self.0.clipboard.lock().clone()
    }

    pub fn set_clipboard(&self, mode: ClipboardMode, uris: Vec<String>) -> KernelResult<()> {
        let uris = uris
            .iter()
            .map(|u| Ok(self.0.vfs.canonicalize(u)?.to_string()))
            .collect::<KernelResult<Vec<_>>>()?;
        let clip = (!uris.is_empty()).then(|| Clipboard {
            mode,
            uris,
            time_ms: now_ms(),
        });
        self.0.set_clipboard(clip);
        Ok(())
    }

    /// Paste the internal clipboard into `target`: a copy, or for `cut` a
    /// move (which empties the clipboard when it completes).
    pub fn paste(
        &self,
        target: &str,
        conflict: ConflictPolicy,
        origin: Origin,
    ) -> KernelResult<String> {
        let clip = self
            .clipboard()
            .ok_or_else(|| KernelError::new("emptyClipboard", "there is nothing to paste"))?;
        let kind = match clip.mode {
            ClipboardMode::Copy => OpKind::Copy,
            ClipboardMode::Cut => OpKind::Move,
        };
        let request = OpRequest::new(kind, clip.uris, Some(target.to_owned())).conflict(conflict);
        self.0.clone().submit(
            request,
            origin,
            Resolutions::default(),
            clip.mode == ClipboardMode::Cut,
        )
    }

    /// Register the native implementation of an `atomo.ops/hooks`
    /// contribution (matched by its `id`; the manifest declares ops,
    /// selector, deadline, failure mode and order).
    pub fn register_hook(&self, contribution_id: &str, hook: Arc<dyn OpHook>) -> KernelResult<()> {
        let spec = self
            .0
            .hook_specs
            .as_ref()
            .map(|f| f())
            .unwrap_or_default()
            .into_iter()
            .find(|s| s.id == contribution_id)
            .ok_or_else(|| {
                KernelError::not_found(format!(
                    "no {HOOKS_POINT} contribution with id `{contribution_id}`"
                ))
            })?;
        self.0.hooks.register(spec, hook);
        Ok(())
    }

    /// Register a hook with an explicit spec (built-in hooks and tests).
    pub fn register_hook_spec(&self, spec: HookSpec, hook: Arc<dyn OpHook>) {
        self.0.hooks.register(spec, hook);
    }

    pub fn unregister_hook(&self, id: &str) -> bool {
        self.0.hooks.unregister(id)
    }

    /// Hook IDs in execution order.
    pub fn hook_order(&self) -> Vec<String> {
        self.0.hooks.ids()
    }

    /// File templates by ID (`atomo.ops/templates`).
    pub fn set_templates(&self, templates: HashMap<String, Template>) {
        *self.0.templates.write() = templates;
    }

    /// Bytes held by the backup store.
    pub fn backup_bytes(&self) -> KernelResult<u64> {
        self.0.backups.used()
    }

    /// Cancel every job (plugin deactivation).
    pub fn shutdown(&self) {
        self.0.shutdown.cancel();
        for job in self.0.jobs.lock().values() {
            job.cancel.cancel();
        }
    }
}

/// Publishes coalesced `ops.jobUpdated` events until the engine goes away.
async fn ticker(engine: Weak<Engine>, stop: CancellationToken) {
    loop {
        tokio::select! {
            _ = tokio::time::sleep(PUBLISH_INTERVAL) => {}
            _ = stop.cancelled() => return,
        }
        let Some(engine) = engine.upgrade() else {
            return;
        };
        let jobs: Vec<_> = engine.jobs.lock().values().cloned().collect();
        for job in jobs {
            engine.flush(&job, false);
        }
    }
}

impl Engine {
    fn next_id(&self, prefix: &str) -> String {
        format!(
            "{prefix}{:011x}-{:06x}",
            now_ms(),
            self.counter.fetch_add(1, Ordering::Relaxed)
        )
    }

    fn cell(&self, id: &str) -> KernelResult<Arc<JobCell>> {
        self.jobs
            .lock()
            .get(id)
            .cloned()
            .ok_or_else(|| KernelError::not_found(format!("no job {id}")))
    }

    /// The scope of `origin`'s jobs, if its principal is restricted.
    fn scope_for(&self, origin: &Origin) -> Option<Arc<dyn JobScope>> {
        let access = self.access.read().clone()?;
        access.scope(&origin.principal)
    }

    fn publish(&self, topic: &str, payload: impl serde::Serialize) {
        (self.publish)(topic, serde_json::to_value(payload).unwrap_or_default());
    }

    fn set_clipboard(&self, clip: Option<Clipboard>) {
        *self.clipboard.lock() = clip.clone();
        (self.context)(
            "clipboard",
            clip.as_ref().map_or(Value::Null, |c| {
                serde_json::to_value(c.mode).unwrap_or_default()
            }),
        );
        self.publish("ops.clipboardChanged", &clip);
    }

    fn undo_changed(&self) {
        let stack = UndoStack {
            undo: self.journal.list(Stack::Undo).unwrap_or_default(),
            redo: self.journal.list(Stack::Redo).unwrap_or_default(),
        };
        (self.context)("canUndo", Value::Bool(!stack.undo.is_empty()));
        (self.context)("canRedo", Value::Bool(!stack.redo.is_empty()));
        self.publish("ops.undoChanged", &stack);
    }
}
