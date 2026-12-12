use std::sync::Mutex;

use std::path::PathBuf;

use atomo_kernel::{CallContext, InvocationSource, Kernel};
use atomo_types::TypesPlugin;
use serde_json::json;

use super::*;
use crate::launch::{LaunchSpec, Launcher, ResolvedApp};
use crate::openers::{self, Opener};
use crate::resolver::AppResolver;
use crate::service::MANY_ITEMS;

/// Records specs instead of launching anything.
#[derive(Default)]
struct Recorder(Mutex<Vec<LaunchSpec>>);

impl Launcher for Recorder {
    fn launch(&self, spec: &LaunchSpec) -> std::io::Result<()> {
        self.0.lock().unwrap().push(spec.clone());
        Ok(())
    }
}

/// Everything with an app reference is "installed" as a binary named after it.
struct AllInstalled;

impl AppResolver for AllInstalled {
    fn resolve(&self, _: Platform, app: &str) -> Option<ResolvedApp> {
        (app != "missing").then(|| ResolvedApp::Binary(PathBuf::from("/bin").join(app)))
    }
}

fn builtin_openers() -> Vec<Opener> {
    let manifest: Value = serde_json::from_str(include_str!("../atomo-plugin.json")).unwrap();
    serde_json::from_value(manifest["contributes"][openers::OPENERS_POINT].clone()).unwrap()
}

fn os(platform: Platform) -> (Os, Arc<Recorder>) {
    let rec = Arc::new(Recorder::default());
    let os = Os::new(
        platform,
        rec.clone(),
        Arc::new(AllInstalled),
        Arc::new(Types::builtin()),
        builtin_openers(),
    );
    (os, rec)
}

fn inv(gesture: bool, resources: Vec<String>) -> Invocation {
    Invocation {
        source: if gesture {
            InvocationSource::Menu
        } else {
            InvocationSource::Plugin
        },
        trusted_gesture: gesture,
        caller: "user".into(),
        window: None,
        resources,
    }
}

fn uri(p: &std::path::Path) -> String {
    url::Url::from_file_path(p).unwrap().to_string()
}

fn programs(rec: &Recorder) -> Vec<Vec<String>> {
    rec.0
        .lock()
        .unwrap()
        .iter()
        .map(|s| {
            std::iter::once(&s.program)
                .chain(&s.args)
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        })
        .collect()
}

#[test]
fn open_requires_gesture_and_existing_local_files() {
    let (os, rec) = os(Platform::Linux);
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("notes.txt");
    std::fs::write(&doc, "hi").unwrap();

    let e = os
        .open(&inv(false, vec![uri(&doc)]), &OpenArgs::default())
        .unwrap_err();
    assert_eq!(e.code, "gestureRequired");
    let e = os
        .open(&inv(true, vec!["sftp://h/x".into()]), &OpenArgs::default())
        .unwrap_err();
    assert_eq!(e.code, "notLocal");
    let e = os
        .open(
            &inv(true, vec![uri(&dir.path().join("gone"))]),
            &OpenArgs::default(),
        )
        .unwrap_err();
    assert_eq!(e.code, "not_found");
    assert_eq!(
        os.open(&inv(true, vec![]), &OpenArgs::default())
            .unwrap_err()
            .code,
        "invalid_params"
    );
    assert!(rec.0.lock().unwrap().is_empty());

    os.open(&inv(true, vec![uri(&doc)]), &OpenArgs::default())
        .unwrap();
    assert_eq!(
        programs(&rec),
        [vec!["xdg-open".to_string(), doc.display().to_string()]]
    );
}

#[cfg(unix)]
#[test]
fn open_refuses_to_execute_without_confirmation() {
    use std::os::unix::fs::PermissionsExt;
    let (os, rec) = os(Platform::MacOs);
    let dir = tempfile::tempdir().unwrap();
    let tool = dir.path().join("deploy");
    std::fs::write(&tool, "#!/bin/sh\nrm -rf /\n").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let e = os
        .open(&inv(true, vec![uri(&tool)]), &OpenArgs::default())
        .unwrap_err();
    assert_eq!(e.code, "wouldExecute");
    assert!(e.message.contains("deploy"));
    assert!(rec.0.lock().unwrap().is_empty());
    os.open(
        &inv(true, vec![uri(&tool)]),
        &OpenArgs {
            confirm_execute: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(programs(&rec)[0][0], "open");
}

#[test]
fn many_items_need_confirmation() {
    let (os, _) = os(Platform::Linux);
    let dir = tempfile::tempdir().unwrap();
    let uris: Vec<String> = (0..=MANY_ITEMS)
        .map(|i| {
            let p = dir.path().join(format!("{i}.txt"));
            std::fs::write(&p, "").unwrap();
            uri(&p)
        })
        .collect();
    assert_eq!(
        os.open(&inv(true, uris.clone()), &OpenArgs::default())
            .unwrap_err()
            .code,
        "tooMany"
    );
    os.open(
        &inv(true, uris),
        &OpenArgs {
            confirm_many: true,
            ..Default::default()
        },
    )
    .unwrap();
}

#[test]
fn reveal_needs_no_gesture() {
    let (os, rec) = os(Platform::MacOs);
    let dir = tempfile::tempdir().unwrap();
    os.reveal(&inv(false, vec![uri(dir.path())])).unwrap();
    assert_eq!(
        programs(&rec),
        [vec![
            "open".to_string(),
            "-R".into(),
            dir.path().display().to_string()
        ]]
    );
}

#[test]
fn open_with_and_openers() {
    let (os, rec) = os(Platform::MacOs);
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("main.rs");
    std::fs::write(&src, "fn main() {}").unwrap();
    let uris = vec![uri(&src)];

    let ranked = os.openers_for(&uris, &Associations::default());
    let ids: Vec<&str> = ranked.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids, ["atomo.os.vscode", "atomo.os.textedit"]);
    assert!(ranked[0].is_default);
    assert!(os
        .openers_for(&["sftp://h/a.rs".into()], &Associations::default())
        .is_empty());
    let folder = os.openers_for(&[uri(dir.path())], &Associations::default());
    assert_eq!(folder[0].id, "atomo.os.vscode.folder");

    let args = OpenWithArgs {
        app: "atomo.os.vscode".into(),
        confirm_many: false,
    };
    assert_eq!(
        os.open_with(&inv(false, uris.clone()), &args)
            .unwrap_err()
            .code,
        "gestureRequired"
    );
    os.open_with(&inv(true, uris.clone()), &args).unwrap();
    assert_eq!(
        programs(&rec),
        [vec![
            "/bin/com.microsoft.VSCode".to_string(),
            src.display().to_string()
        ]]
    );
    let missing = OpenWithArgs {
        app: "nope".into(),
        confirm_many: false,
    };
    assert_eq!(
        os.open_with(&inv(true, uris.clone()), &missing)
            .unwrap_err()
            .code,
        "not_found"
    );
    let windows_only = OpenWithArgs {
        app: "atomo.os.notepad".into(),
        confirm_many: false,
    };
    assert_eq!(
        os.open_with(&inv(true, uris), &windows_only)
            .unwrap_err()
            .code,
        "unsupported"
    );
}

#[test]
fn terminal_in_folder_or_parent() {
    let (os, rec) = os(Platform::MacOs);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "").unwrap();
    assert_eq!(
        os.open_terminal(&inv(false, vec![])).unwrap_err().code,
        "gestureRequired"
    );
    os.open_terminal(&inv(true, vec![uri(&file)])).unwrap();
    assert_eq!(
        programs(&rec),
        [vec![
            "open".to_string(),
            "-a".into(),
            "Terminal".into(),
            dir.path().display().to_string()
        ]]
    );
}

#[test]
fn paths() {
    let out = native_paths(&["sftp://h/x".into()]);
    assert_eq!(out, [None]);
    #[cfg(unix)]
    assert_eq!(
        native_paths(&["file:///a%20b/c".into()]),
        [Some("/a b/c".to_string())]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_methods_and_command_gating() {
    let kernel = Kernel::builder(tokio::runtime::Handle::current())
        .native(TypesPlugin)
        .native(OsPlugin)
        .start()
        .unwrap();
    let registry = kernel.registry();
    let info = registry.plugin("atomo.os").unwrap();
    assert_eq!(info.error, None, "{:?}", info.warnings);
    assert!(kernel.service::<Os>().unwrap().openers().len() >= 4);

    let p = kernel
        .call(CallContext::default(), "os.platform", Value::Null)
        .await
        .unwrap();
    assert_eq!(p["os"], Platform::current().as_str());
    assert!(p["volumes"].is_array());
    let paths = kernel
        .call(
            CallContext::default(),
            "os.paths",
            json!({ "uris": ["sftp://h/x"] }),
        )
        .await
        .unwrap();
    assert_eq!(paths, json!([null]));
    let openers = kernel
        .call(
            CallContext::default(),
            "os.openers",
            json!({ "uris": ["file:///definitely/not/here.rs"] }),
        )
        .await
        .unwrap();
    assert_eq!(openers, json!([]));

    // Commands from a plugin (no gesture) never launch.
    let dir = tempfile::tempdir().unwrap();
    for id in ["atomo.os.open", "atomo.os.openTerminal"] {
        let e = kernel
            .execute_command(id, json!({}), inv(false, vec![uri(dir.path())]))
            .await
            .unwrap_err();
        assert_eq!(e.code, "gestureRequired", "{id}");
    }
    let e = kernel
        .execute_command(
            "atomo.os.openWith",
            json!({ "app": "atomo.os.vscode" }),
            inv(false, vec![uri(dir.path())]),
        )
        .await
        .unwrap_err();
    assert_eq!(e.code, "gestureRequired");
    // Arguments are schema-checked.
    let e = kernel
        .execute_command("atomo.os.openWith", json!({}), inv(true, vec![]))
        .await
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
}
