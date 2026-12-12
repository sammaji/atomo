//! Per-instance state: memory limits, per-call deadlines, host-resource
//! quotas and the deny-by-default WASI context.

use std::sync::Arc;
use std::time::{Duration, Instant};

use wasmtime::component::{Resource, ResourceTable};
use wasmtime::{ResourceLimiter, Store, UpdateDeadline};
use wasmtime_wasi::p2::pipe::MemoryOutputPipe;
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use crate::engine::TICK;
use crate::imports::BlobState;
use crate::log::LogSink;
use crate::net::NetHost;

/// Host-resource quotas: a guest must not be able to make the host exhaust
/// its own memory, disk reads or log output on the guest's behalf.
#[derive(Debug, Clone)]
pub struct Quotas {
    /// Largest `read-at` (longer requests are clamped).
    pub max_read_len: u32,
    /// Bytes all blobs may deliver to the guest during one call.
    pub max_read_per_call: u64,
    /// Blobs one instance may hold open at once.
    pub max_open_blobs: usize,
    /// Log lines per call; later lines are dropped (one notice is logged).
    pub max_log_lines_per_call: u32,
    /// Characters kept of one log message.
    pub max_log_message: usize,
    /// Bytes of guest stderr kept (panic messages); writes beyond it trap.
    pub stderr_capacity: usize,
    /// Entries a listing may return in total.
    pub max_list_entries: usize,
    /// HTTP requests one call may make (networked worlds).
    pub max_http_requests_per_call: u32,
    /// Response bytes all HTTP requests of one call may deliver.
    pub max_http_bytes_per_call: u64,
}

impl Default for Quotas {
    fn default() -> Self {
        Quotas {
            max_read_len: 16 << 20,
            max_read_per_call: 512 << 20,
            max_open_blobs: 4,
            max_log_lines_per_call: 64,
            max_log_message: 2048,
            stderr_capacity: 64 << 10,
            max_list_entries: 1 << 20,
            max_http_requests_per_call: 64,
            max_http_bytes_per_call: 256 << 20,
        }
    }
}

/// Why a call failed, as the host saw it (set before a trap unwinds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    Deadline(Duration),
    Memory { cap: usize },
    Quota(String),
}

/// The current call's clock: deadlines count guest time only (time spent in
/// host calls, e.g. waiting for a slow outer file or a web server, is not
/// the guest's), with a wall-clock backstop.
#[derive(Debug, Clone)]
pub struct CallState {
    pub started: Instant,
    pub in_host: Duration,
    pub timeout: Duration,
    pub bytes_read: u64,
    pub log_lines: u32,
    pub http_requests: u32,
    pub http_bytes: u64,
}

impl CallState {
    fn new(timeout: Duration) -> Self {
        CallState {
            started: Instant::now(),
            in_host: Duration::ZERO,
            timeout,
            bytes_read: 0,
            log_lines: 0,
            http_requests: 0,
            http_bytes: 0,
        }
    }

    /// When the wall-clock backstop ends the call.
    pub fn wall_deadline(&self) -> Instant {
        self.started + self.timeout * WALL_FACTOR
    }
}

/// Wall-clock backstop: a call may take at most this many times its timeout
/// in total, host time included.
pub const WALL_FACTOR: u32 = 6;

/// Memory, table and instance limits. Recording the fault lets the host
/// attribute the trap precisely.
pub struct Limiter {
    pub memory_cap: usize,
    pub fault: Option<Fault>,
}

impl ResourceLimiter for Limiter {
    fn memory_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > self.memory_cap {
            self.fault = Some(Fault::Memory {
                cap: self.memory_cap,
            });
            return Err(wasmtime::format_err!(
                "memory limit of {} MiB exceeded",
                self.memory_cap >> 20
            ));
        }
        Ok(true)
    }

    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(desired <= 1 << 20)
    }

    fn instances(&self) -> usize {
        64
    }
    fn tables(&self) -> usize {
        64
    }
    fn memories(&self) -> usize {
        16
    }
}

pub struct StoreData {
    pub plugin: Arc<str>,
    pub limiter: Limiter,
    pub table: ResourceTable,
    pub wasi: WasiCtx,
    pub stderr: MemoryOutputPipe,
    pub rt: tokio::runtime::Handle,
    pub call: CallState,
    pub quotas: Quotas,
    pub log: LogSink,
    /// A host-side quota fault (the guest got an error value, not a trap).
    pub quota_fault: Option<String>,
    pub open_blobs: usize,
    /// Settings, HTTP and tokens, for networked worlds only.
    pub net: Option<Arc<NetHost>>,
}

impl WasiView for StoreData {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

/// A wall clock frozen at the epoch: pure plugins get no time of day.
struct FrozenClock;

impl wasmtime_wasi::HostWallClock for FrozenClock {
    fn resolution(&self) -> Duration {
        Duration::from_secs(1)
    }
    fn now(&self) -> Duration {
        Duration::ZERO
    }
}

impl StoreData {
    pub fn new(
        plugin: Arc<str>,
        memory_cap: usize,
        quotas: Quotas,
        log: LogSink,
        rt: tokio::runtime::Handle,
    ) -> StoreData {
        let stderr = MemoryOutputPipe::new(quotas.stderr_capacity);
        let wasi = WasiCtx::builder()
            .stderr(stderr.clone())
            .wall_clock(FrozenClock)
            .insecure_random(wasmtime_wasi::Deterministic::new(vec![
                0x5a, 0xa5, 0x3c, 0xc3,
            ]))
            .insecure_random_seed(0x0a70_0a70)
            .allow_tcp(false)
            .allow_udp(false)
            .allow_ip_name_lookup(false)
            .build();
        StoreData {
            plugin,
            limiter: Limiter {
                memory_cap,
                fault: None,
            },
            table: ResourceTable::new(),
            wasi,
            stderr,
            rt,
            call: CallState::new(Duration::from_secs(5)),
            quotas,
            log,
            quota_fault: None,
            open_blobs: 0,
            net: None,
        }
    }

    /// The guest's stderr so far (a panic message), trimmed.
    pub fn stderr_text(&self) -> String {
        let bytes = self.stderr.contents();
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim();
        let tail: String = text
            .chars()
            .rev()
            .take(600)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        tail
    }

    pub fn push_blob(&mut self, blob: BlobState) -> wasmtime::Result<Resource<BlobState>> {
        if self.open_blobs >= self.quotas.max_open_blobs {
            return Err(wasmtime::format_err!(
                "open-blob quota of {} exceeded",
                self.quotas.max_open_blobs
            ));
        }
        self.open_blobs += 1;
        Ok(self.table.push(blob)?)
    }

    pub fn drop_blob(&mut self, blob: Resource<BlobState>) {
        if self.table.delete(blob).is_ok() {
            self.open_blobs = self.open_blobs.saturating_sub(1);
        }
    }
}

/// Arm the per-call clock and the epoch deadline before calling the guest.
pub fn begin_call(store: &mut Store<StoreData>, timeout: Duration) {
    let data = store.data_mut();
    data.call = CallState::new(timeout);
    data.limiter.fault = None;
    data.quota_fault = None;
    store.set_epoch_deadline(ticks(timeout));
}

fn ticks(d: Duration) -> u64 {
    (d.as_millis() / TICK.as_millis()).max(1) as u64 + 1
}

/// A fresh store for `plugin`, with limits and the deadline callback.
pub fn new_store(engine: &wasmtime::Engine, data: StoreData) -> Store<StoreData> {
    let mut store = Store::new(engine, data);
    store.limiter(|d| &mut d.limiter);
    store.epoch_deadline_callback(|mut ctx| {
        let call = &ctx.data().call;
        let wall = call.started.elapsed();
        let guest = wall.saturating_sub(call.in_host);
        if guest >= call.timeout || wall >= call.timeout * WALL_FACTOR {
            let timeout = call.timeout;
            ctx.data_mut().limiter.fault = Some(Fault::Deadline(timeout));
            return Ok(UpdateDeadline::Interrupt);
        }
        Ok(UpdateDeadline::Continue(ticks(call.timeout - guest)))
    });
    store
}
