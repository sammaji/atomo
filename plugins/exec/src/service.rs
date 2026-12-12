//! The `exec.run` gate: who may run what, where, and how much.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use atomo_kernel::{CallContext, Caller, ErrorCode, Kernel, KernelError, KernelResult, Principal};
use atomo_vfs::{rights::local_path, uri};
use parking_lot::Mutex;
use tokio::sync::Semaphore;

use crate::path::{is_executable, SearchPath};
use crate::run::{self, Spec};
use crate::{env, ExecRunParams, ExecRunResult};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_TIMEOUT: Duration = Duration::from_secs(600);
/// Bytes kept per output stream.
pub const MAX_OUTPUT: usize = 16 << 20;
const MAX_STDIN: usize = 16 << 20;
/// Arguments, counted in bytes (operating systems cap the command line).
const MAX_ARGS_BYTES: usize = 256 << 10;
/// Programs one plugin may have running at once.
const MAX_RUNNING: usize = 4;
/// Longest command line the audit log records.
const AUDIT_CHARS: usize = 200;

/// The service behind `exec.run` (also usable by native code).
pub struct Exec {
    kernel: Kernel,
    search: SearchPath,
    running: Mutex<HashMap<String, Arc<Semaphore>>>,
}

impl Exec {
    pub fn new(kernel: Kernel) -> Exec {
        // Nothing a plugin can write to may shadow a program.
        let mut excluded = kernel.plugin_dirs();
        let config = kernel.config();
        excluded.extend(
            [&config.data_dir, &config.config_dir, &config.cache_dir]
                .into_iter()
                .flatten()
                .cloned(),
        );
        Exec {
            search: SearchPath::from_env(&excluded),
            kernel,
            running: Default::default(),
        }
    }

    pub async fn run(&self, call: &CallContext, p: ExecRunParams) -> KernelResult<ExecRunResult> {
        let who = principal(call, p.plugin.clone())?;
        if !atomo_kernel::atomo_manifest::is_valid_binary(&p.program) {
            return Err(KernelError::invalid_params(format!(
                "`{}` is neither a program name nor an absolute path",
                p.program
            )));
        }
        let args_bytes: usize = p.args.iter().map(String::len).sum();
        if args_bytes > MAX_ARGS_BYTES || p.stdin.as_ref().is_some_and(|s| s.len() > MAX_STDIN) {
            return Err(KernelError::invalid_params("arguments or input too large"));
        }
        let broker = self.kernel.broker();
        broker
            .authorize(&who, "exec", std::slice::from_ref(&p.program))
            .await?;
        let program = self.resolve(&p.program)?;
        let cwd = match &p.cwd {
            Some(cwd) => self.working_dir(&who, cwd).await?,
            None => std::env::temp_dir(),
        };
        let _slot = self.slot(&who)?;
        broker.record(&who, "exec", &command_line(&p.program, &p.args), "run");

        let cancel = self.kernel.call_cancellation(call);
        let spec = Spec {
            program,
            args: p.args,
            cwd,
            env: env::scrubbed(self.search.joined()),
            stdin: p.stdin.map(String::into_bytes),
            timeout: p
                .timeout_ms
                .map_or(DEFAULT_TIMEOUT, Duration::from_millis)
                .min(MAX_TIMEOUT),
            max_output: MAX_OUTPUT,
        };
        let outcome = run::run(spec, cancel.token()).await.map_err(|e| {
            if e.kind() == std::io::ErrorKind::Interrupted {
                KernelError::new("cancelled", "the program was stopped")
            } else {
                KernelError::new(ErrorCode::Io, format!("{}: {e}", p.program))
            }
        })?;
        Ok(ExecRunResult {
            code: outcome.code,
            stdout: String::from_utf8_lossy(&outcome.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&outcome.stderr).into_owned(),
            timed_out: outcome.timed_out,
            truncated: outcome.truncated,
        })
    }

    /// The executable a declared program name stands for.
    fn resolve(&self, program: &str) -> KernelResult<PathBuf> {
        let path = Path::new(program);
        let found = if path.is_absolute() {
            is_executable(path).then(|| path.to_owned())
        } else {
            self.search.find(program)
        };
        found.ok_or_else(|| KernelError::not_found(format!("`{program}` is not installed")))
    }

    /// The working directory for `cwd`: readable by the caller as named and
    /// after resolving symlinks, and a directory.
    async fn working_dir(&self, who: &Principal, cwd: &str) -> KernelResult<PathBuf> {
        let url = uri::canonicalize(cwd)?;
        let path = (url.scheme() == "file")
            .then(|| local_path(&url))
            .flatten()
            .ok_or_else(|| KernelError::invalid_params(format!("`{cwd}` is not a local folder")))?;
        let broker = self.kernel.broker();
        broker.authorize(who, "fs.read", &[url.to_string()]).await?;
        let real = std::fs::canonicalize(&path)
            .map_err(|_| KernelError::not_found(format!("`{cwd}` does not exist")))?;
        if real != path {
            let real_url = atomo_vfs::Url::from_file_path(&real).map_err(|()| {
                KernelError::invalid_params(format!("`{cwd}` is not a local folder"))
            })?;
            broker
                .authorize(who, "fs.read", &[real_url.to_string()])
                .await?;
        }
        if !real.is_dir() {
            return Err(KernelError::invalid_params(format!(
                "`{cwd}` is not a folder"
            )));
        }
        Ok(real)
    }

    /// One of the caller's running slots, or `rate_limited`.
    fn slot(&self, who: &Principal) -> KernelResult<tokio::sync::OwnedSemaphorePermit> {
        let semaphore = self
            .running
            .lock()
            .entry(who.to_string())
            .or_insert_with(|| Arc::new(Semaphore::new(MAX_RUNNING)))
            .clone();
        semaphore.try_acquire_owned().map_err(|_| {
            KernelError::new(
                ErrorCode::RateLimited,
                format!("{who} already runs {MAX_RUNNING} programs"),
            )
        })
    }
}

/// Who a call runs for. Programs always run on behalf of a plugin: the
/// shell must name the in-realm plugin it relays for.
fn principal(call: &CallContext, claimed: Option<String>) -> KernelResult<Principal> {
    match (&call.caller, claimed) {
        (Caller::Plugin(id), _) => Ok(Principal::Plugin(id.clone())),
        (Caller::Shell, Some(id)) => Ok(Principal::Plugin(id)),
        (Caller::Shell, None) => Err(KernelError::invalid_params(
            "missing `plugin`: programs run on behalf of a plugin",
        )),
    }
}

/// `program arg…`, shortened for the audit log.
fn command_line(program: &str, args: &[String]) -> String {
    let mut line = program.to_owned();
    for a in args {
        line.push(' ');
        line.push_str(a);
        if line.chars().count() > AUDIT_CHARS {
            break;
        }
    }
    if line.chars().count() > AUDIT_CHARS {
        line = line.chars().take(AUDIT_CHARS).collect::<String>() + "…";
    }
    line
}

#[cfg(test)]
pub(crate) fn audit_line(program: &str, args: &[String]) -> String {
    command_line(program, args)
}
