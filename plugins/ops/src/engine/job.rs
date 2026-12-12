//! A job's shared state: the snapshot clients see, plus what control calls
//! change while the job's task waits.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use atomo_kernel::KernelResult;
use parking_lot::Mutex;
use tokio::sync::{watch, Notify};
use tokio_util::sync::CancellationToken;

use super::{cancelled, Engine, FINISHED_KEPT, PUBLISH_INTERVAL};
use crate::access::JobScope;
use crate::journal::now_ms;
use crate::model::{
    ErrorDecision, ErrorPolicy, Job, JobProgress, JobState, OpKind, OpRequest, Origin, Resolutions,
    UndoRecord,
};

/// What a job runs.
pub(super) enum JobInput {
    Request(OpRequest),
    /// An undo record (or, with `redo`, a redo record).
    Record {
        record: UndoRecord,
        redo: bool,
    },
}

pub(super) struct JobSt {
    pub snap: Job,
    pub resolutions: Resolutions,
    /// New resolutions arrived while waiting.
    pub resolved: bool,
    pub confirmed: bool,
    pub paused: bool,
    pub decision: Option<ErrorDecision>,
    /// A decision the user applied to all later failures.
    pub sticky_decision: Option<ErrorDecision>,
    /// Throughput sampling: when and at how many bytes the last sample was.
    rate_t: Instant,
    rate_bytes: u64,
    /// The job reached the journal (it has a `jobs` row and activity entry).
    pub began: bool,
}

pub(super) struct JobCell {
    pub id: String,
    pub origin: Origin,
    /// The principal's scope when it is restricted.
    pub scope: Option<Arc<dyn JobScope>>,
    pub kind: OpKind,
    pub input: JobInput,
    pub error_policy: ErrorPolicy,
    /// Empty the clipboard when the job completes (paste of a cut).
    pub clear_clipboard: bool,
    pub cancel: CancellationToken,
    pub st: Mutex<JobSt>,
    pub wake: Notify,
    pub done: watch::Sender<bool>,
    pub states: watch::Sender<JobState>,
    dirty: AtomicBool,
    last_publish: Mutex<Option<Instant>>,
}

/// Everything needed to create a job.
pub(super) struct NewJob {
    pub id: String,
    pub scope: Option<Arc<dyn JobScope>>,
    pub kind: OpKind,
    pub description: String,
    pub origin: Origin,
    pub input: JobInput,
    pub error_policy: ErrorPolicy,
    pub resolutions: Resolutions,
    pub clear_clipboard: bool,
}

impl JobCell {
    pub fn snapshot(&self) -> Job {
        self.st.lock().snap.clone()
    }

    pub fn update(&self, f: impl FnOnce(&mut JobSt)) {
        f(&mut self.st.lock());
        self.dirty.store(true, Ordering::Release);
    }

    pub fn state(&self) -> JobState {
        self.st.lock().snap.state
    }

    /// Wait until `cond` holds (re-checked on every wake), or cancellation.
    pub async fn wait_until(&self, cond: impl Fn(&mut JobSt) -> bool) -> KernelResult<()> {
        loop {
            if cond(&mut self.st.lock()) {
                return Ok(());
            }
            tokio::select! {
                _ = self.wake.notified() => {}
                _ = self.cancel.cancelled() => return Err(cancelled()),
            }
        }
    }

    /// Count `n` bytes as transferred (or, with `add == false`, take them
    /// back after a failed transfer) and refresh throughput and ETA.
    pub fn add_bytes(&self, n: u64, add: bool) {
        self.update(|s| {
            let p = &mut s.snap.progress;
            if add {
                p.bytes_done += n;
            } else {
                p.bytes_done = p.bytes_done.saturating_sub(n);
            }
            let dt = s.rate_t.elapsed();
            if dt >= Duration::from_millis(250) {
                let delta = p.bytes_done.saturating_sub(s.rate_bytes);
                let rate = (delta as f64 / dt.as_secs_f64()) as u64;
                // Exponential smoothing keeps the ETA from jumping around.
                p.throughput = if p.throughput == 0 {
                    rate
                } else {
                    (p.throughput * 7 + rate * 3) / 10
                };
                s.rate_t = Instant::now();
                s.rate_bytes = p.bytes_done;
                p.eta_ms = (p.throughput > 0).then(|| {
                    p.bytes_total.saturating_sub(p.bytes_done) * 1000 / p.throughput.max(1)
                });
            }
        });
    }
}

impl Engine {
    pub(super) fn new_job(&self, new: NewJob) -> Arc<JobCell> {
        let job = Arc::new(JobCell {
            id: new.id.clone(),
            origin: new.origin.clone(),
            scope: new.scope,
            kind: new.kind,
            input: new.input,
            error_policy: new.error_policy,
            clear_clipboard: new.clear_clipboard,
            cancel: self.shutdown.child_token(),
            st: Mutex::new(JobSt {
                snap: Job {
                    id: new.id.clone(),
                    kind: new.kind,
                    description: new.description,
                    state: JobState::Planning,
                    origin: new.origin,
                    created_ms: now_ms(),
                    finished_ms: None,
                    plan_id: None,
                    progress: JobProgress::default(),
                    conflicts: Vec::new(),
                    confirmation: None,
                    pending_error: None,
                    errors: Vec::new(),
                    error_count: 0,
                    veto: None,
                    notes: Vec::new(),
                    failure: None,
                    created: Vec::new(),
                    undo_id: None,
                    undoable: false,
                },
                resolutions: new.resolutions,
                resolved: false,
                confirmed: false,
                paused: false,
                decision: None,
                sticky_decision: None,
                rate_t: Instant::now(),
                rate_bytes: 0,
                began: false,
            }),
            wake: Notify::new(),
            done: watch::channel(false).0,
            states: watch::channel(JobState::Planning).0,
            dirty: AtomicBool::new(true),
            last_publish: Mutex::new(None),
        });
        let mut jobs = self.jobs.lock();
        jobs.insert(new.id, job.clone());
        let finished: Vec<String> = jobs
            .iter()
            .filter(|(_, j)| j.state().is_finished())
            .map(|(id, _)| id.clone())
            .collect();
        if finished.len() > FINISHED_KEPT {
            for id in &finished[..finished.len() - FINISHED_KEPT] {
                jobs.remove(id);
            }
        }
        job
    }

    /// Publish `ops.jobUpdated` if the job changed (and not too soon after
    /// the last one, unless forced).
    pub(super) fn flush(&self, job: &JobCell, force: bool) {
        if !job.dirty.load(Ordering::Acquire) {
            return;
        }
        let mut last = job.last_publish.lock();
        if !force && last.is_some_and(|t| t.elapsed() < PUBLISH_INTERVAL) {
            return;
        }
        job.dirty.store(false, Ordering::Release);
        *last = Some(Instant::now());
        drop(last);
        self.publish("ops.jobUpdated", job.snapshot());
    }

    pub(super) fn set_state(&self, job: &JobCell, state: JobState) {
        job.update(|s| s.snap.state = state);
        job.states.send_replace(state);
        self.flush(job, false);
    }
}
