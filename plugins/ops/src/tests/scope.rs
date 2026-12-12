//! Jobs act with the caller's grants, never with atomo.ops's own: a plugin can
//! only operate on what it holds, a job keeps the invocation's grants until
//! it ends, and expanded plans are checked step by step.

use atomo_kernel::{
    ActivationContext, Binding, CallContext, Caller, Invocation, InvocationSource, Kernel,
    KernelResult, Principal, RuntimeHost, Scope, Tier,
};
use atomo_vfs::VfsPlugin;
use serde_json::json;

use super::*;
use crate::{OpCommandResult, OpsPlugin};

/// Runs `acme.tidy`'s "wasm" backend: its command trashes the selection
/// through `atomo.ops.trash`, as the plugin (delegation, not a gesture).
struct Host;

impl RuntimeHost for Host {
    fn runtime(&self) -> atomo_kernel::atomo_manifest::BackendRuntime {
        atomo_kernel::atomo_manifest::BackendRuntime::Wasm
    }
    fn activate(
        &self,
        manifest: &atomo_kernel::atomo_manifest::Manifest,
        _dir: Option<&std::path::Path>,
        ctx: &mut ActivationContext<'_>,
    ) -> KernelResult<()> {
        let (k, me) = (ctx.kernel(), manifest.id.clone());
        ctx.command("acme.tidy.trash", move |inv: Invocation, args: Value| {
            let (k, me) = (k.clone(), me.clone());
            async move {
                let call = CallContext {
                    sink: None,
                    caller: Caller::Plugin(me),
                };
                let id = args["command"]
                    .as_str()
                    .unwrap_or("atomo.ops.trash")
                    .to_owned();
                let mut params =
                    json!({ "id": id, "source": "plugin", "resources": inv.resources });
                params["args"] = args["args"].clone();
                k.call(call, "commands.execute", params).await
            }
        })
    }
}

const TIDY: &str = r#"{
  "manifestVersion": 1, "id": "acme.tidy", "version": "1.0.0", "displayName": "Tidy",
  "description": "", "engines": { "atomo": "^0.1.0" }, "backend": { "runtime": "wasm" },
  "contributes": { "commands": [
    { "id": "acme.tidy.trash", "title": "Tidy", "access": ["selection:write"] }
  ] }
}"#;

fn kernel() -> (Kernel, MemFs, Ops) {
    let kernel = Kernel::builder(tokio::runtime::Handle::current())
        .native(VfsPlugin)
        .native(atomo_fs_memory::FsMemoryPlugin)
        .native(OpsPlugin)
        .runtime_host(Arc::new(Host))
        .manifest(TIDY, Tier::Dev)
        .start()
        .unwrap();
    let mem = kernel.service::<MemFs>().unwrap();
    let ops = kernel.service::<Ops>().unwrap();
    (kernel, (*mem).clone(), (*ops).clone())
}

fn as_plugin(resources: &[&Url]) -> Invocation {
    Invocation {
        source: InvocationSource::Plugin,
        trusted_gesture: false,
        caller: "acme.tidy".into(),
        window: None,
        resources: resources.iter().map(|u| u.to_string()).collect(),
    }
}

fn menu(resources: &[&Url]) -> Invocation {
    Invocation {
        source: InvocationSource::Menu,
        trusted_gesture: true,
        caller: "user".into(),
        ..as_plugin(resources)
    }
}

fn result(v: Value) -> OpCommandResult {
    serde_json::from_value(v).unwrap()
}

#[tokio::test]
async fn a_selection_grant_outlives_the_invocation_for_its_job_only() {
    let (k, mem, ops) = kernel();
    let a = mem.seed_file("/docs/a.txt", "a");
    let _b = mem.seed_file("/docs/b.txt", "b");
    // The user selects a.txt and runs the plugin's command from a menu.
    let r = result(
        k.execute_command("acme.tidy.trash", json!({}), menu(&[&a]))
            .await
            .unwrap(),
    );
    // The command returned (its invocation grants are gone); the job still
    // runs on the grant it retained, then drops it.
    let job = completed(&ops, r.job_id.as_deref().unwrap()).await;
    assert_eq!(job.origin.principal, "acme.tidy");
    assert!(!mem.exists("/docs/a.txt") && mem.exists("/docs/b.txt"));
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(k.broker().grants(Some("acme.tidy")).is_empty());
    // b.txt was never selected: the plugin cannot pass it on.
    let b = mem.uri("/docs/b.txt");
    let err = k
        .call(
            CallContext {
                sink: None,
                caller: Caller::Plugin("acme.tidy".into()),
            },
            "commands.execute",
            json!({ "id": "atomo.ops.trash", "source": "plugin", "resources": [b.as_str()] }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "forbidden");
    assert!(mem.exists("/docs/b.txt"));
}

#[tokio::test]
async fn plugin_jobs_stay_inside_the_callers_grants() {
    let (k, mem, ops) = kernel();
    let who = Principal::parse("acme.tidy");
    let src = mem.seed_dir("/src");
    mem.seed_file("/src/a.txt", "a");
    let out = mem.seed_dir("/out");
    let elsewhere = mem.seed_dir("/elsewhere");
    k.broker()
        .grant_standing(&who, "fs.read", Scope::Tree(src.to_string()), "user", false)
        .unwrap();
    k.broker()
        .grant_standing(
            &who,
            "fs.create",
            Scope::Tree(out.to_string()),
            "user",
            false,
        )
        .unwrap();
    // Allowed: read /src, create in /out.
    let r = result(
        k.execute_command(
            "atomo.ops.copyTo",
            json!({ "target": out.as_str() }),
            as_plugin(&[&src]),
        )
        .await
        .unwrap(),
    );
    completed(&ops, r.job_id.as_deref().unwrap()).await;
    assert!(mem.exists("/out/src/a.txt"));
    // Denied at admission: a target it may not write, a source it may not move.
    for (cmd, target) in [("atomo.ops.copyTo", &elsewhere), ("atomo.ops.moveTo", &out)] {
        let err = k
            .execute_command(
                cmd,
                json!({ "target": target.as_str() }),
                as_plugin(&[&src]),
            )
            .await
            .unwrap_err();
        assert_eq!(err.code, "forbidden", "{cmd}");
    }
    // A dry run is a read too.
    let err = k
        .execute_command(
            "atomo.ops.copyTo",
            json!({ "target": out.as_str(), "dryRun": true }),
            as_plugin(&[&elsewhere]),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "forbidden");
    // The user is not confined.
    let r = result(
        k.execute_command(
            "atomo.ops.copyTo",
            json!({ "target": elsewhere.as_str() }),
            menu(&[&src]),
        )
        .await
        .unwrap(),
    );
    completed(&ops, r.job_id.as_deref().unwrap()).await;
}

#[tokio::test]
async fn expanded_steps_are_checked_against_the_denylist() {
    let (k, mem, ops) = kernel();
    let who = Principal::parse("acme.tidy");
    // A broad grant over a project that holds a credential file.
    let proj = mem.seed_dir("/proj");
    mem.seed_file("/proj/code.rs", "fn main() {}");
    mem.seed_file("/proj/.npmrc", "//registry.npmjs.org/:_authToken=x");
    let out = mem.seed_dir("/out");
    for (right, at) in [("fs.read", &proj), ("fs.create", &out)] {
        k.broker()
            .grant_standing(&who, right, Scope::Tree(at.to_string()), "user", false)
            .unwrap();
    }
    let r = result(
        k.execute_command(
            "atomo.ops.copyTo",
            json!({ "target": out.as_str() }),
            as_plugin(&[&proj]),
        )
        .await
        .unwrap(),
    );
    let job = done(&ops, r.job_id.as_deref().unwrap()).await;
    assert_eq!(job.state, JobState::Failed);
    assert_eq!(job.failure.unwrap().code, "forbidden");
    assert!(!mem.exists("/out/proj/.npmrc"));
    // The retained grants ended with the job.
    let _ = Binding::Persistent;
    assert!(k
        .broker()
        .grants(Some("acme.tidy"))
        .iter()
        .all(|g| g.kind == atomo_kernel::GrantKind::Standing));
}
