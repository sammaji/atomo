//! `exec.run` through a real kernel, as a sandboxed plugin calls it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use atomo_kernel::{CallContext, Caller, Kernel, KernelError, Tier};
use atomo_vfs::{Url, VfsPlugin};
use serde_json::{json, Value};

use super::*;

const PLUGIN: &str = "acme.git";

fn manifest(id: &str, binaries: &[&str]) -> &'static str {
    let m = json!({
        "manifestVersion": 1, "id": id, "version": "1.0.0", "displayName": "Git",
        "description": "", "engines": { "atomo": "^0.1.0" }, "frontend": { "runtime": "sandbox" },
        "permissions": { "required": [
            { "id": "exec", "binaries": binaries, "reason": "to run git" }
        ] }
    });
    Box::leak(m.to_string().into_boxed_str())
}

struct World {
    kernel: Kernel,
    /// A folder the plugin may read, and one it may not.
    granted: PathBuf,
    other: PathBuf,
    _tmp: tempfile::TempDir,
}

fn url(p: &Path) -> String {
    Url::from_file_path(p).unwrap().to_string()
}

impl World {
    fn new() -> World {
        let tmp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(tmp.path()).unwrap();
        let (granted, other) = (base.join("repo"), base.join("other"));
        std::fs::create_dir_all(&granted).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let kernel = Kernel::builder(tokio::runtime::Handle::current())
            .native(VfsPlugin)
            .native(ExecPlugin)
            .manifest(manifest(PLUGIN, &["echo", "/bin/sh"]), Tier::Dev)
            .manifest(manifest("acme.unconsented", &["echo"]), Tier::Dev)
            .start()
            .unwrap();
        kernel.consent(PLUGIN, true).unwrap();
        let who = atomo_kernel::Principal::Plugin(PLUGIN.into());
        kernel
            .broker()
            .grant_standing(
                &who,
                "fs.read",
                atomo_kernel::Scope::Tree(url(&granted)),
                "user",
                false,
            )
            .unwrap();
        World {
            kernel,
            granted,
            other,
            _tmp: tmp,
        }
    }

    fn as_plugin(&self, id: &str) -> CallContext {
        CallContext {
            sink: None,
            caller: Caller::Plugin(id.into()),
        }
    }

    async fn run(&self, params: Value) -> Result<ExecRunResult, KernelError> {
        self.run_as(PLUGIN, params).await
    }

    async fn run_as(&self, id: &str, params: Value) -> Result<ExecRunResult, KernelError> {
        let out = self
            .kernel
            .call(self.as_plugin(id), "exec.run", params)
            .await?;
        Ok(serde_json::from_value(out).unwrap())
    }

    async fn sh(&self, script: &str) -> Result<ExecRunResult, KernelError> {
        self.run(json!({ "program": "/bin/sh", "args": ["-c", script], "cwd": url(&self.granted) }))
            .await
    }
}

fn code<T: std::fmt::Debug>(r: Result<T, KernelError>) -> String {
    match r {
        Ok(v) => format!("ok: {v:?}"),
        Err(e) => e.code.to_string(),
    }
}

#[cfg(unix)]
fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks for existence.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[cfg(unix)]
async fn eventually_dead(pid: i32) -> bool {
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        if !alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_a_declared_program_with_verbatim_arguments() {
    let w = World::new();
    let out = w
        .run(json!({ "program": "echo", "args": ["hello", "$HOME", "a b;", "*"] }))
        .await
        .unwrap();
    assert_eq!(out.stdout, "hello $HOME a b; *\n");
    assert_eq!(
        (out.code, out.timed_out, out.truncated),
        (Some(0), false, false)
    );

    let line = w
        .kernel
        .broker()
        .summary(PLUGIN)
        .unwrap()
        .lines
        .into_iter()
        .find(|l| l.right == "exec")
        .unwrap();
    assert_eq!(
        line.text,
        "Can run echo and /bin/sh with your full user permissions"
    );

    // The run is audited with its command line.
    let log = w.kernel.broker().audit_log(Some(PLUGIN), 50).unwrap();
    assert!(log
        .iter()
        .any(|e| e.decision == "run" && e.resource == "echo hello $HOME a b; *"));
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_what_was_not_declared_or_consented() {
    let w = World::new();
    // Not declared.
    assert_eq!(code(w.run(json!({ "program": "ls" })).await), "forbidden");
    // Declared as a name, asked for as a path (or the other way round).
    assert_eq!(
        code(w.run(json!({ "program": "/bin/echo" })).await),
        "forbidden"
    );
    assert_eq!(code(w.run(json!({ "program": "sh" })).await), "forbidden");
    // Relative paths never name a program.
    for trick in ["./echo", "bin/echo", "../echo", "echo ", ""] {
        assert_eq!(
            code(w.run(json!({ "program": trick })).await),
            "invalid_params",
            "{trick:?}"
        );
    }
    // Declared, but the user has not consented.
    assert_eq!(
        code(
            w.run_as("acme.unconsented", json!({ "program": "echo" }))
                .await
        ),
        "forbidden"
    );
    // The shell relays for a named plugin only.
    let shell = w
        .kernel
        .call(
            CallContext::default(),
            "exec.run",
            json!({ "program": "echo" }),
        )
        .await;
    assert_eq!(code(shell), "invalid_params");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_working_directory_must_be_readable() {
    let w = World::new();
    let out = w.sh("pwd").await.unwrap();
    assert_eq!(out.stdout.trim_end(), w.granted.to_string_lossy());

    let outside = json!({ "program": "echo", "cwd": url(&w.other) });
    assert_eq!(code(w.run(outside).await), "forbidden");
    // A symlink inside the grant does not lead out of it.
    std::os::unix::fs::symlink(&w.other, w.granted.join("link")).unwrap();
    let linked = json!({ "program": "echo", "cwd": url(&w.granted.join("link")) });
    assert_eq!(code(w.run(linked).await), "forbidden");
    let remote = json!({ "program": "echo", "cwd": "mem:///x" });
    assert_eq!(code(w.run(remote).await), "invalid_params");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_environment_is_scrubbed_and_input_is_passed() {
    std::env::set_var("ATOMO_TEST_SECRET", "hunter2");
    let w = World::new();
    let out = w.sh("echo \"[$ATOMO_TEST_SECRET]\"; cat").await.unwrap();
    assert_eq!(out.stdout, "[]\n");
    let fed = w
        .run(json!({ "program": "/bin/sh", "args": ["-c", "cat"], "stdin": "piped in" }))
        .await
        .unwrap();
    assert_eq!(fed.stdout, "piped in");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn output_is_capped() {
    let w = World::new();
    let out = w
        .sh("head -c 17000000 /dev/zero; echo done >&2")
        .await
        .unwrap();
    assert!(out.truncated);
    assert_eq!(out.stdout.len(), service::MAX_OUTPUT);
    assert_eq!(out.stderr, "done\n");
    assert_eq!(out.code, Some(0));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_timeout_kills_the_whole_process_group() {
    let w = World::new();
    let started = Instant::now();
    let out = w
        .run(json!({
            "program": "/bin/sh",
            "args": ["-c", "sleep 30 & echo $!; wait"],
            "timeoutMs": 300
        }))
        .await
        .unwrap();
    assert!(out.timed_out);
    assert_eq!(out.code, None);
    assert!(started.elapsed() < Duration::from_secs(5));
    let grandchild: i32 = out.stdout.trim().parse().unwrap();
    assert!(
        eventually_dead(grandchild).await,
        "the background sleep survived"
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_the_call_kills_the_program() {
    let w = World::new();
    let pid_file = w.granted.join("pid");
    let script = format!("echo $$ > '{}'; sleep 30", pid_file.display());
    let read_pid = || async {
        for _ in 0..200 {
            if let Some(pid) = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
            {
                return pid;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the program never started");
    };

    // Unsubscribing from a streamed call.
    let started = Arc::new(parking_lot::Mutex::new(None::<Value>));
    let seen = started.clone();
    let call = CallContext {
        sink: Some(Arc::new(move |v: Value| {
            if v["type"] == "started" {
                *seen.lock() = Some(v["subscriptionId"].clone());
            }
        })),
        caller: Caller::Plugin(PLUGIN.into()),
    };
    let params = json!({ "program": "/bin/sh", "args": ["-c", script], "cwd": url(&w.granted) });
    let running = tokio::spawn({
        let (k, call, params) = (w.kernel.clone(), call.clone(), params.clone());
        async move { k.call(call, "exec.run", params).await }
    });
    let pid = read_pid().await;
    let id = started.lock().clone().unwrap();
    w.kernel
        .call(call, "events.unsubscribe", json!({ "subscriptionId": id }))
        .await
        .unwrap();
    assert_eq!(code(running.await.unwrap()), "cancelled");
    assert!(eventually_dead(pid).await);

    // Dropping the call.
    std::fs::remove_file(&pid_file).unwrap();
    let running = tokio::spawn({
        let (k, call) = (w.kernel.clone(), w.as_plugin(PLUGIN));
        async move { k.call(call, "exec.run", params).await }
    });
    let pid = read_pid().await;
    running.abort();
    assert!(eventually_dead(pid).await);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_runs_a_few_programs_at_a_time() {
    let w = World::new();
    let mut running = Vec::new();
    for _ in 0..4 {
        let (k, call) = (w.kernel.clone(), w.as_plugin(PLUGIN));
        running.push(tokio::spawn(async move {
            k.call(
                call,
                "exec.run",
                json!({ "program": "/bin/sh", "args": ["-c", "sleep 1"] }),
            )
            .await
        }));
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        code(w.run(json!({ "program": "echo" })).await),
        "rate_limited"
    );
    for r in running {
        r.await.unwrap().unwrap();
    }
    assert!(w.run(json!({ "program": "echo" })).await.is_ok());
}

#[test]
fn audit_lines_are_shortened() {
    let args = vec!["x".repeat(500)];
    let line = service::audit_line("git", &args);
    assert_eq!(line.chars().count(), 201);
    assert!(line.starts_with("git xxx") && line.ends_with('…'));
}

#[cfg(unix)]
#[test]
fn the_search_path_cannot_be_planted() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(tmp.path()).unwrap();
    let plant = |dir: &Path, mode: u32| {
        std::fs::create_dir_all(dir).unwrap();
        let exe = dir.join("echo");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let open = base.join("open");
    let plugins = base.join("plugins/acme.git");
    let fine = base.join("fine");
    plant(&open, 0o777);
    plant(&plugins, 0o755);
    plant(&fine, 0o755);
    let path = std::env::join_paths([
        PathBuf::from("."),
        PathBuf::from("relative/bin"),
        open.clone(),
        plugins.clone(),
        fine.clone(),
    ])
    .unwrap();
    let search = path::SearchPath::new(Some(path), &[base.join("plugins")]);
    assert_eq!(search.find("echo"), Some(fine.join("echo")));
    assert!(!search.dirs().contains(&open));
    assert!(search.dirs().iter().all(|d| d.is_absolute()));
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
}
