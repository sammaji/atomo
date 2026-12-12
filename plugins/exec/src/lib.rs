//! `atomo.exec`: lets a plugin run the programs it declared, with the
//! user's consent.
//!
//! `exec.run {program, args, cwd?, stdin?, timeoutMs?}` →
//! `{code, stdout, stderr, timedOut, truncated}` (see [`ExecRunParams`]).
//!
//! A program runs with the user's full authority, outside every other
//! check, so the gate is strict:
//!
//! - **Declared and consented.** The plugin's `exec` permission must list
//!   the program (`"binaries": ["git"]`), exactly as it is asked for: a bare
//!   name, looked up on a trusted search path ([`path`]) at call time, or an
//!   absolute path. The broker checks the right per call (consent, "Always
//!   allow", rate limit) and audits it.
//! - **No shell.** Arguments go to the program verbatim; standard input is
//!   closed unless given.
//! - **Scrubbed environment** ([`env`]): identity, locale, temporary folder
//!   and the trusted `PATH` only. Programs that would prompt (git asking for
//!   credentials) must be told not to by the plugin's arguments.
//! - **Working directory**: a `file:` folder the plugin may read, checked as
//!   named and as resolved through symlinks.
//! - **Bounded**: output capped per stream, a timeout (default 30 s), a
//!   few programs at a time per plugin. On timeout, cancellation
//!   (`events.unsubscribe` of a streamed call) or a dropped call, the
//!   program's whole process group is killed.
//! - **Audited**: each run is recorded with the program and its arguments
//!   (shortened), never its input or output.

mod env;
pub mod path;
mod run;
mod service;
mod types;

use std::sync::Arc;

use atomo_kernel::{ActivationContext, KernelResult, NativePlugin};

pub use service::Exec;
pub use types::{ExecRunParams, ExecRunResult};

pub struct ExecPlugin;

impl NativePlugin for ExecPlugin {
    fn manifest(&self) -> &'static str {
        include_str!("../atomo-plugin.json")
    }

    fn activate(&self, ctx: &mut ActivationContext<'_>) -> KernelResult<()> {
        let exec = Arc::new(Exec::new(ctx.kernel()));
        ctx.provide(exec.clone());
        ctx.api("exec.run", move |call, params: ExecRunParams| {
            let exec = exec.clone();
            async move { exec.run(&call, params).await }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
