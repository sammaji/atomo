//! Starting processes. Nothing goes through a shell: paths are separate
//! arguments, always absolute (so they can't be read as options), and the
//! only "raw" argument is Windows' `/select,"path"`, whose quoting is ours
//! and whose path cannot contain `"` on Windows.

mod path;
mod specs;

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub use path::find_program;
pub use specs::{open_default, open_with, reveal, terminal, ResolvedApp};

/// One process to start.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LaunchSpec {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub cwd: Option<PathBuf>,
    /// Windows only: append `args` verbatim (`raw_arg`), not with MSVC quoting.
    pub raw_args: bool,
    /// Windows only: give the child its own console window (`cmd.exe`).
    pub new_console: bool,
    /// Wait for exit and treat a non-zero status as failure (so the next
    /// alternative is tried). Otherwise spawning is success.
    pub wait: bool,
}

impl LaunchSpec {
    pub fn new(program: impl Into<OsString>) -> Self {
        LaunchSpec {
            program: program.into(),
            ..Default::default()
        }
    }

    pub fn arg(mut self, a: impl Into<OsString>) -> Self {
        self.args.push(a.into());
        self
    }

    pub fn args<I: IntoIterator<Item = A>, A: Into<OsString>>(mut self, args: I) -> Self {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn cwd(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cwd = Some(dir.into());
        self
    }

    pub fn wait(mut self) -> Self {
        self.wait = true;
        self
    }
}

/// Starts processes. The real one spawns; tests record.
pub trait Launcher: Send + Sync {
    fn launch(&self, spec: &LaunchSpec) -> io::Result<()>;

    /// Try alternatives in order; the first that succeeds wins.
    fn launch_first(&self, specs: &[LaunchSpec]) -> io::Result<()> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "nothing to launch");
        for spec in specs {
            match self.launch(spec) {
                Ok(()) => return Ok(()),
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

/// Spawns with null stdio, detached; reaps non-waited children on a thread.
pub struct SystemLauncher;

impl Launcher for SystemLauncher {
    fn launch(&self, spec: &LaunchSpec) -> io::Result<()> {
        let mut cmd = Command::new(&spec.program);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            if spec.raw_args {
                spec.args.iter().for_each(|a| {
                    cmd.raw_arg(a);
                });
            } else {
                cmd.args(&spec.args);
            }
            if spec.new_console {
                const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
                cmd.creation_flags(CREATE_NEW_CONSOLE);
            }
        }
        #[cfg(not(windows))]
        cmd.args(&spec.args);
        if let Some(dir) = &spec.cwd {
            cmd.current_dir(dir);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = cmd.spawn()?;
        if spec.wait {
            let status = child.wait()?;
            if !status.success() {
                return Err(io::Error::other(format!(
                    "{} exited with {status}",
                    spec.program.to_string_lossy()
                )));
            }
        } else {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_first_falls_through() {
        struct Fails(std::sync::Mutex<Vec<String>>);
        impl Launcher for Fails {
            fn launch(&self, spec: &LaunchSpec) -> io::Result<()> {
                let name = spec.program.to_string_lossy().into_owned();
                self.0.lock().unwrap().push(name.clone());
                if name == "ok" {
                    Ok(())
                } else {
                    Err(io::Error::other("no"))
                }
            }
        }
        let l = Fails(Default::default());
        l.launch_first(&[
            LaunchSpec::new("a"),
            LaunchSpec::new("ok"),
            LaunchSpec::new("c"),
        ])
        .unwrap();
        assert_eq!(*l.0.lock().unwrap(), ["a", "ok"]);
        assert!(l.launch_first(&[]).is_err());
    }
}
