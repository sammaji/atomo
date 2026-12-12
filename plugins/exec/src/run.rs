//! Running one program: no shell, piped output with a cap, a deadline, and
//! the whole process group killed on timeout or cancellation.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

/// How long a killed program gets to release its pipes.
const KILL_GRACE: Duration = Duration::from_secs(2);

/// What to run.
pub struct Spec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    pub stdin: Option<Vec<u8>>,
    pub timeout: Duration,
    /// Bytes kept per output stream.
    pub max_output: usize,
}

/// How it ended.
#[derive(Debug, Default)]
pub struct Outcome {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    pub truncated: bool,
}

#[derive(Default)]
struct Capture {
    bytes: Vec<u8>,
    truncated: bool,
}

/// Read `pipe` to its end, keeping at most `max` bytes. Reading continues
/// past the cap so the program never blocks on a full pipe.
async fn drain(mut pipe: impl AsyncRead + Unpin, max: usize, into: Arc<Mutex<Capture>>) {
    let mut buf = vec![0u8; 64 << 10];
    loop {
        match pipe.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                let mut c = into.lock();
                let room = max.saturating_sub(c.bytes.len());
                c.bytes.extend_from_slice(&buf[..n.min(room)]);
                c.truncated |= n > room;
            }
        }
    }
}

/// Kills the program's process group when dropped while armed (the call
/// was cancelled by dropping its future).
struct GroupKiller(Option<u32>);

impl GroupKiller {
    fn kill(&mut self) {
        if let Some(pid) = self.0.take() {
            kill_group(pid);
        }
    }

    /// The program exited on its own; its group is left alone.
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for GroupKiller {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(unix)]
fn kill_group(pid: u32) {
    let Ok(pgid) = libc::pid_t::try_from(pid) else {
        return;
    };
    // SAFETY: signalling a process group we created; ESRCH (already gone)
    // is fine.
    unsafe {
        libc::kill(-pgid, libc::SIGKILL);
    }
}

#[cfg(not(unix))]
fn kill_group(_pid: u32) {}

enum End {
    Exited(io::Result<ExitStatus>),
    TimedOut,
    Cancelled,
}

/// Run `spec` until it exits, times out or `cancel` fires. `Err` with
/// `Interrupted` means cancelled.
pub async fn run(spec: Spec, cancel: &CancellationToken) -> io::Result<Outcome> {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .current_dir(&spec.cwd)
        .env_clear()
        .envs(spec.env.iter().map(|(k, v)| (k, v)))
        .stdin(if spec.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Its own process group, so whatever it starts dies with it.
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn()?;
    let mut killer = GroupKiller(child.id());

    let feeder = match (child.stdin.take(), spec.stdin) {
        (Some(mut pipe), Some(data)) => Some(tokio::spawn(async move {
            let _ = pipe.write_all(&data).await;
        })),
        _ => None,
    };
    let (out, err) = (
        Arc::new(Mutex::new(Capture::default())),
        Arc::new(Mutex::new(Capture::default())),
    );
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    let capture = {
        let (out, err) = (out.clone(), err.clone());
        async move {
            tokio::join!(
                drain(stdout, spec.max_output, out),
                drain(stderr, spec.max_output, err)
            );
        }
    };
    tokio::pin!(capture);

    let end = tokio::select! {
        (status, ()) = async { tokio::join!(child.wait(), &mut capture) } => End::Exited(status),
        _ = tokio::time::sleep(spec.timeout) => End::TimedOut,
        _ = cancel.cancelled() => End::Cancelled,
    };
    let timed_out = matches!(end, End::TimedOut);
    let status = match end {
        End::Exited(status) => {
            killer.disarm();
            status?
        }
        End::TimedOut | End::Cancelled => {
            killer.kill();
            let _ = child.start_kill();
            let status = tokio::time::timeout(KILL_GRACE, child.wait()).await;
            // Something that left the group may still hold the pipes.
            let _ = tokio::time::timeout(KILL_GRACE, &mut capture).await;
            if !timed_out {
                return Err(io::ErrorKind::Interrupted.into());
            }
            match status {
                Ok(s) => s?,
                Err(_) => return Err(io::Error::other("the program could not be stopped")),
            }
        }
    };
    if let Some(f) = feeder {
        f.abort();
    }
    let (out, err) = (
        std::mem::take(&mut *out.lock()),
        std::mem::take(&mut *err.lock()),
    );
    Ok(Outcome {
        code: status.code(),
        stdout: out.bytes,
        stderr: err.bytes,
        timed_out,
        truncated: out.truncated || err.truncated,
    })
}
