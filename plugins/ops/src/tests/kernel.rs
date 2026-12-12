//! Through a real kernel: commands, protocol methods, events, settings, and a
//! plugin registering a hook from its manifest contribution.

use atomo_kernel::{
    ActivationContext, CallContext, Caller, EventMessage, Invocation, InvocationSource, Kernel,
    KernelResult, NativePlugin, Tier,
};
use atomo_vfs::VfsPlugin;
use serde_json::json;

use super::*;
use crate::hooks::{HookDecision, HookFuture, OpHook, PlanSummary};
use crate::{OpCommandResult, OpsPlugin, Plan, UndoStack};

/// A plugin that forbids moves into `/vault`, via a manifest-declared hook.
struct Guard;

struct NoVault;

impl OpHook for NoVault {
    fn will_apply<'a>(&'a self, summary: &'a PlanSummary) -> HookFuture<'a, HookDecision> {
        Box::pin(async move {
            HookDecision::Veto {
                reason: format!("{} item(s) would enter the vault", summary.matched.len()),
            }
        })
    }
}

impl NativePlugin for Guard {
    fn manifest(&self) -> &'static str {
        r#"{
          "manifestVersion": 1, "id": "test.guard", "version": "0.1.0",
          "displayName": "Guard", "description": "test",
          "engines": { "atomo": "^0.1.0" }, "backend": { "runtime": "native" },
          "dependencies": { "atomo.ops": "^0.1.0" },
          "contributes": {
            "atomo.ops/hooks": [{
              "id": "test.guard.vault", "ops": ["move", "copy"],
              "selector": { "globs": ["/vault/**"] },
              "deadlineMs": 500, "onTimeout": "fail-closed", "order": "pre"
            }]
          }
        }"#
    }

    fn activate(&self, ctx: &mut ActivationContext<'_>) -> KernelResult<()> {
        let ops = ctx.service::<Ops>()?;
        ops.register_hook("test.guard.vault", Arc::new(NoVault))?;
        assert_eq!(
            ops.register_hook("test.guard.undeclared", Arc::new(NoVault))
                .unwrap_err()
                .code,
            "not_found"
        );
        Ok(())
    }
}

fn kernel() -> (Kernel, MemFs, Ops) {
    let kernel = Kernel::builder(tokio::runtime::Handle::current())
        .native(VfsPlugin)
        .native(atomo_fs_memory::FsMemoryPlugin)
        .native(OpsPlugin)
        .native(Guard)
        .start()
        .unwrap();
    let mem = kernel.service::<MemFs>().unwrap();
    let ops = kernel.service::<Ops>().unwrap();
    (kernel, (*mem).clone(), (*ops).clone())
}

fn gesture(resources: &[&Url]) -> Invocation {
    Invocation {
        source: InvocationSource::Menu,
        trusted_gesture: true,
        caller: "user".into(),
        window: None,
        resources: resources.iter().map(|u| u.to_string()).collect(),
    }
}

fn from_plugin(resources: &[&Url]) -> Invocation {
    Invocation {
        source: InvocationSource::Plugin,
        trusted_gesture: false,
        caller: "acme.cleaner".into(),
        ..gesture(resources)
    }
}

async fn exec(k: &Kernel, id: &str, args: Value, inv: Invocation) -> KernelResult<OpCommandResult> {
    k.execute_command(id, args, inv)
        .await
        .map(|v| serde_json::from_value(v).unwrap())
}

async fn call(k: &Kernel, caller: Caller, method: &str, params: Value) -> KernelResult<Value> {
    k.call(CallContext { sink: None, caller }, method, params)
        .await
}

#[tokio::test]
async fn commands_cover_the_file_menu() {
    let (k, mem, ops) = kernel();
    let info = k.registry().plugin("atomo.ops").cloned().unwrap();
    assert_eq!(info.state, atomo_kernel::PluginState::Active);
    assert!(info.error.is_none() && info.warnings.is_empty(), "{info:?}");
    assert!(k
        .registry()
        .plugin("test.guard")
        .unwrap()
        .warnings
        .is_empty());
    let home = mem.seed_dir("/home");

    // New Folder: a free name, returned for selection.
    let r = exec(
        &k,
        "atomo.ops.newFolder",
        json!({ "parent": home.as_str() }),
        gesture(&[]),
    )
    .await
    .unwrap();
    assert_eq!(r.uri.as_deref(), Some("mem:///home/untitled%20folder"));
    assert_eq!(r.state, Some(JobState::Completed));
    let r = exec(&k, "atomo.ops.newFolder", json!({}), gesture(&[&home]))
        .await
        .unwrap();
    assert_eq!(r.uri.as_deref(), Some("mem:///home/untitled%20folder%202"));

    // New File from a contributed template.
    let r = exec(
        &k,
        "atomo.ops.newFile",
        json!({ "parent": home.as_str(), "template": "atomo.ops.markdown" }),
        gesture(&[]),
    )
    .await
    .unwrap();
    assert_eq!(r.uri.as_deref(), Some("mem:///home/untitled.md"));
    assert_eq!(text(&mem, "/home/untitled.md"), "# Untitled\n");

    // Rename returns the new URI; a taken name asks.
    let md = mem.uri("/home/untitled.md");
    let r = exec(
        &k,
        "atomo.ops.rename",
        json!({ "newName": "notes.md" }),
        gesture(&[&md]),
    )
    .await
    .unwrap();
    assert_eq!(r.uri.as_deref(), Some("mem:///home/notes.md"));
    let notes = mem.uri("/home/notes.md");
    let r = exec(
        &k,
        "atomo.ops.rename",
        json!({ "newName": "untitled folder" }),
        gesture(&[&notes]),
    )
    .await
    .unwrap();
    assert_eq!(r.state, Some(JobState::NeedsResolution));
    ops.cancel(r.job_id.as_deref().unwrap()).unwrap();

    // Duplicate: next to the original.
    let r = exec(&k, "atomo.ops.duplicate", json!({}), gesture(&[&notes]))
        .await
        .unwrap();
    assert_eq!(r.uri.as_deref(), Some("mem:///home/notes%202.md"));

    // Copy + paste; cut + paste.
    let dest = mem.seed_dir("/dest");
    let r = exec(&k, "atomo.ops.copy", json!({}), gesture(&[&notes]))
        .await
        .unwrap();
    assert_eq!(r.count, Some(1));
    let clip = call(&k, Caller::Shell, "ops.clipboard", json!({}))
        .await
        .unwrap();
    assert_eq!(clip["mode"], "copy");
    let r = exec(
        &k,
        "atomo.ops.paste",
        json!({ "target": dest.as_str() }),
        gesture(&[]),
    )
    .await
    .unwrap();
    completed(&ops, r.job_id.as_deref().unwrap()).await;
    assert!(mem.exists("/dest/notes.md") && mem.exists("/home/notes.md"));
    exec(&k, "atomo.ops.cut", json!({}), gesture(&[&notes]))
        .await
        .unwrap();
    let r = exec(
        &k,
        "atomo.ops.paste",
        json!({ "target": dest.as_str(), "conflict": "keepBoth" }),
        gesture(&[]),
    )
    .await
    .unwrap();
    completed(&ops, r.job_id.as_deref().unwrap()).await;
    assert!(!mem.exists("/home/notes.md") && mem.exists("/dest/notes 2.md"));
    assert_eq!(
        call(&k, Caller::Shell, "ops.clipboard", json!({}))
            .await
            .unwrap(),
        Value::Null
    );

    // Move To with a dry run first: nothing happens.
    let dup = mem.uri("/home/notes 2.md");
    let r = exec(
        &k,
        "atomo.ops.moveTo",
        json!({ "target": dest.as_str(), "dryRun": true }),
        gesture(&[&dup]),
    )
    .await
    .unwrap();
    assert!(r.job_id.is_none());
    assert_eq!(r.plan.unwrap().conflicts.len(), 1);
    assert!(mem.exists("/home/notes 2.md"));

    // Trash, then undo through the command.
    let r = exec(&k, "atomo.ops.trash", json!({}), gesture(&[&dup]))
        .await
        .unwrap();
    completed(&ops, r.job_id.as_deref().unwrap()).await;
    assert!(!mem.exists("/home/notes 2.md"));
    let stack: UndoStack = serde_json::from_value(
        call(&k, Caller::Shell, "ops.undoStack", json!({}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(stack.undo[0].description, "Move “notes 2.md” to the Trash");
    let r = exec(&k, "atomo.ops.undo", json!({}), gesture(&[]))
        .await
        .unwrap();
    completed(&ops, r.job_id.as_deref().unwrap()).await;
    assert!(mem.exists("/home/notes 2.md"));
    let r = exec(&k, "atomo.ops.redo", json!({}), gesture(&[]))
        .await
        .unwrap();
    completed(&ops, r.job_id.as_deref().unwrap()).await;
    assert!(!mem.exists("/home/notes 2.md"));

    // Delete permanently needs `confirmed: true` (the kernel validates args).
    let d = mem.uri("/dest/notes.md");
    let err = exec(&k, "atomo.ops.deletePermanently", json!({}), gesture(&[&d]))
        .await
        .unwrap_err();
    assert_eq!(err.code, "invalid_params");
    let r = exec(
        &k,
        "atomo.ops.deletePermanently",
        json!({ "confirmed": true }),
        gesture(&[&d]),
    )
    .await
    .unwrap();
    let job = completed(&ops, r.job_id.as_deref().unwrap()).await;
    assert!(!job.undoable && !mem.exists("/dest/notes.md"));

    let activity = call(&k, Caller::Shell, "ops.activity", json!({ "limit": 3 }))
        .await
        .unwrap();
    assert_eq!(activity.as_array().unwrap().len(), 3);
    assert_eq!(activity[0]["summary"], "Delete “notes.md” permanently");
    assert_eq!(activity[0]["undoable"], false);

    // Context keys for when-clauses.
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert_eq!(
        k.context().get("plugin.atomo.ops.canUndo"),
        Some(&json!(true))
    );
}

#[tokio::test]
async fn protocol_plan_apply_jobs_and_confirm() {
    let (k, mem, ops) = kernel();
    let mut events = k.events().subscribe(vec!["ops".into()]);
    let a = mem.seed_file("/r/a.txt", "a");
    let b = mem.seed_file("/r/b.txt", "b");

    // Bulk rename preview = a plan; apply it.
    let request = json!({ "kind": "rename", "sources": [a.as_str(), b.as_str()], "options": { "names": ["1.txt", "2.txt"] } });
    let plan: Plan = serde_json::from_value(
        call(&k, Caller::Shell, "ops.plan", json!({ "request": request }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(plan.steps.len(), 2);
    assert!(mem.exists("/r/a.txt"));
    let applied = call(&k, Caller::Shell, "ops.apply", json!({ "planId": plan.id }))
        .await
        .unwrap();
    let job_id = applied["jobId"].as_str().unwrap().to_owned();
    completed(&ops, &job_id).await;
    assert_eq!(mem.children("/r"), ["1.txt", "2.txt"]);
    assert_eq!(
        call(&k, Caller::Shell, "ops.apply", json!({ "planId": plan.id }))
            .await
            .unwrap_err()
            .code,
        "not_found"
    );
    let job = call(&k, Caller::Shell, "jobs.get", json!({ "jobId": job_id }))
        .await
        .unwrap();
    assert_eq!(job["state"], "completed");
    assert_eq!(job["origin"]["principal"], "user");
    let list = call(&k, Caller::Shell, "jobs.list", json!({}))
        .await
        .unwrap();
    assert!(list
        .as_array()
        .unwrap()
        .iter()
        .any(|j| j["id"] == job_id.as_str()));

    // A plugin's mass trash trips the circuit breaker; the plugin cannot
    // confirm it, the shell can.
    k.set_setting("ops.circuitBreaker.maxItems", Some(json!(1)))
        .unwrap();
    let one = mem.uri("/r/1.txt");
    let two = mem.uri("/r/2.txt");
    // The plugin acts with its own grants: give it the folder.
    k.broker()
        .grant_standing(
            &atomo_kernel::Principal::parse("acme.cleaner"),
            "fs.write",
            atomo_kernel::Scope::Tree(mem.uri("/r").to_string()),
            "user",
            false,
        )
        .unwrap();
    let r = exec(&k, "atomo.ops.trash", json!({}), from_plugin(&[&one, &two]))
        .await
        .unwrap();
    let id = r.job_id.unwrap();
    let job = ops.settle(&id).await.unwrap();
    assert_eq!(job.state, JobState::NeedsConfirmation);
    assert_eq!(
        call(
            &k,
            Caller::Plugin("acme.cleaner".into()),
            "jobs.confirm",
            json!({ "jobId": id })
        )
        .await
        .unwrap_err()
        .code,
        "forbidden"
    );
    call(&k, Caller::Shell, "jobs.confirm", json!({ "jobId": id }))
        .await
        .unwrap();
    completed(&ops, &id).await;
    assert!(mem.children("/r").is_empty());

    // Events: updates and completions arrive on the bus.
    let mut seen = Vec::new();
    while let Ok(Some(EventMessage::Event { event: e })) =
        tokio::time::timeout(std::time::Duration::from_millis(300), events.recv()).await
    {
        seen.push(e.topic.clone());
    }
    for topic in ["ops.jobUpdated", "ops.completed", "ops.undoChanged"] {
        assert!(
            seen.iter().any(|t| t == topic),
            "{topic} missing from {seen:?}"
        );
    }

    // Pause / resume / cancel / resolve on unknown jobs are not_found.
    for m in ["jobs.pause", "jobs.resume", "jobs.cancel"] {
        assert_eq!(
            call(&k, Caller::Shell, m, json!({ "jobId": "nope" }))
                .await
                .unwrap_err()
                .code,
            "not_found"
        );
    }
    assert_eq!(
        call(
            &k,
            Caller::Shell,
            "jobs.resolve",
            json!({ "jobId": "nope", "itemId": 0, "decision": "skip" })
        )
        .await
        .unwrap_err()
        .code,
        "not_found"
    );
    assert_eq!(
        call(&k, Caller::Shell, "ops.interrupted", json!({}))
            .await
            .unwrap(),
        json!([])
    );
}

#[tokio::test]
async fn a_plugin_hook_from_its_manifest_vetoes_with_attribution() {
    let (k, mem, ops) = kernel();
    assert_eq!(
        ops.hook_order(),
        ["atomo.ops.protectedFolders", "test.guard.vault"]
    );
    let f = mem.seed_file("/f.txt", "f");
    let vault = mem.seed_dir("/vault");
    let r = exec(
        &k,
        "atomo.ops.moveTo",
        json!({ "target": vault.as_str() }),
        gesture(&[&f]),
    )
    .await
    .unwrap();
    let job = done(&ops, r.job_id.as_deref().unwrap()).await;
    let veto = job.veto.unwrap();
    assert_eq!(
        (
            veto.hook.as_str(),
            veto.plugin.as_str(),
            veto.reason.as_str()
        ),
        (
            "test.guard.vault",
            "test.guard",
            "1 item(s) would enter the vault"
        )
    );
    assert!(mem.exists("/f.txt"));
    // Elsewhere, the hook's selector does not match.
    let r = exec(
        &k,
        "atomo.ops.copyTo",
        json!({ "target": mem.seed_dir("/ok").as_str() }),
        gesture(&[&f]),
    )
    .await
    .unwrap();
    completed(&ops, r.job_id.as_deref().unwrap()).await;

    // Protected folders from settings, through the kernel.
    k.set_setting("ops.protectedFolders", Some(json!(["mem:///ok"])))
        .unwrap();
    let copy = mem.uri("/ok/f.txt");
    let r = exec(&k, "atomo.ops.trash", json!({}), gesture(&[&copy]))
        .await
        .unwrap();
    let job = done(&ops, r.job_id.as_deref().unwrap()).await;
    assert_eq!(job.failure.unwrap().code, "vetoed");
    let _ = Tier::Core;
}
