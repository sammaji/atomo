# Atomo Plugin Specification

**Version:** 0.1.0 (draft)
**Status:** Design
**Audience:** Atomo core developers and plugin authors

Atomo is an extensible file manager built on Tauri (React frontend, Rust backend). Nearly everything beyond the shell — viewers, filesystems, background jobs, themes, workflow nodes, statistics — is a plugin. This document specifies the core architecture and the contract plugin authors build against.

---

## 1. Architecture Overview

```
┌────────────────────────────────────────────────────────────────────┐
│                        WebView (React 19)                          │
│  ┌──────────────┐  ┌───────────────────────────────────────────┐  │
│  │  App Shell    │  │  UI Plugin Runtime                        │  │
│  │  layout, tabs │  │  ESM modules loaded via plugin://          │  │
│  │  cmd palette  │  │  shared React via import map               │  │
│  │  settings UI  │  │  render into registered slots              │  │
│  └──────┬───────┘  └───────────────┬───────────────────────────┘  │
│         │      UI Extension Registry / Command Bus / Event Bus     │
└─────────┼──────────────────────────┼──────────────────────────────┘
          │        Tauri IPC (typed commands + event channels)
┌─────────┼──────────────────────────┼──────────────────────────────┐
│         ▼                          ▼            Host Core (Rust)   │
│  ┌────────────┐ ┌───────────┐ ┌──────────┐ ┌───────────────────┐  │
│  │ VFS Engine │ │ Job Sched │ │ Watcher  │ │ Permission Broker │  │
│  │ providers, │ │ progress, │ │ Service  │ │ manifest scopes,  │  │
│  │ uri router │ │ cancel    │ │ debounce │ │ user grants       │  │
│  └─────┬──────┘ └─────┬─────┘ └────┬─────┘ └───────────────────┘  │
│        │              │            │                               │
│  ┌─────┴──────────────┴────────────┴─────────────────────────┐    │
│  │  Worker Plugin Host                                        │    │
│  │  ┌─────────────────────┐   ┌────────────────────────────┐ │    │
│  │  │ WASM runtime         │   │ Sidecar supervisor         │ │    │
│  │  │ (wasmtime, WASI p2)  │   │ (JSON-RPC over stdio)      │ │    │
│  │  └─────────────────────┘   └────────────────────────────┘ │    │
│  └───────────────────────────────────────────────────────────┘    │
│  ┌───────────────────────────────────────────────────────────┐    │
│  │  Plugin Registry: discovery, manifest validation,          │    │
│  │  install/update/remove, activation lifecycle               │    │
│  └───────────────────────────────────────────────────────────┘    │
└────────────────────────────────────────────────────────────────────┘
```

### Design principles

1. **Everything through the VFS.** The UI never touches `std::fs` or Tauri's fs API directly. All file operations route through the Virtual File System engine, so a Google Drive mount, an archive-as-folder view, or an S3 bucket behaves identically to the local disk.
2. **Two plugin planes, one package.** A plugin ships a single package that may contain a **UI entry** (React, runs in the webview) and/or a **worker entry** (WASM or sidecar, runs host-side). Small plugins are UI-only; a filesystem provider is worker-only; a file-conversion plugin ships both (worker does the work, UI contributes the context-menu action and progress panel).
3. **Declare, then activate lazily.** The manifest declares every contribution statically so the shell can render menus, viewers lists, and settings *without loading plugin code*. Code loads only when an activation event fires (VS Code model).
4. **Capabilities, not trust.** Workers are sandboxed (WASM/WASI or supervised sidecar). Every privileged operation goes through the Permission Broker against scopes declared in the manifest and granted by the user at install time.
5. **First-class DX.** Plugin authors write TypeScript + React with a typed SDK, get HMR in dev mode, and scaffold with one command. Worker authors write Rust (or anything compiling to WASI, or any language for sidecars).

---

## 2. Plugin Package Format

A plugin is a directory (zipped as `.atomoplugin` for distribution):

```
hello-viewer/
├── atomo.json          # manifest (required)
├── dist/
│   ├── ui.js           # ESM bundle, UI entry (optional)
│   └── worker.wasm     # WASI component, worker entry (optional)
├── bin/                # sidecar binaries, per-target (optional)
│   └── ffmpeg-aarch64-apple-darwin
├── assets/             # icons, fonts, static files
│   └── icon.svg
├── themes/             # theme token files (if contributing themes)
└── README.md
```

Installed plugins live in `<app-data>/plugins/<plugin-id>/<version>/`. Plugin-private mutable state lives in `<app-data>/plugin-data/<plugin-id>/` (the only disk path a plugin can access without an explicit fs scope).

---

## 3. The Manifest (`atomo.json`)

The manifest is the single source of truth for identity, entry points, permissions, activation, and contributions. It is validated against a JSON Schema on install and on every load.

```jsonc
{
  "$schema": "https://atomo.app/schemas/plugin-v1.json",
  "id": "com.example.markdown-viewer",   // reverse-DNS, globally unique
  "name": "Markdown Viewer",
  "version": "1.2.0",                     // semver
  "description": "Rendered preview for Markdown files",
  "author": "Jane Doe",
  "license": "MIT",
  "icon": "assets/icon.svg",

  "engines": {
    "atomo": ">=0.3.0",                   // host app version range
    "api": "1"                            // plugin API major version
  },

  "entries": {
    "ui": "dist/ui.js",                   // ESM module, default-exports activate()
    "worker": {
      "type": "wasm",                     // "wasm" | "sidecar"
      "module": "dist/worker.wasm"
    }
  },

  "activation": [
    "onView:markdown-preview",            // lazy: load when contribution is used
    "onFileViewer:com.example.markdown-viewer.preview",
    "onCommand:markdown.exportPdf"
    // other events: "onStartup" (discouraged), "onFilesystem:<scheme>",
    // "onWorkflowNode:<id>", "onWatch", "onSettings:<section>"
  ],

  "permissions": [
    { "type": "fs", "scope": "workspace", "access": "read" },
    { "type": "net", "hosts": ["api.example.com"] }
  ],

  "contributes": {
    // …see §5, Extension Points
  },

  "settingsSchema": {
    // JSON Schema; shell auto-generates the settings UI (§5.9)
  }
}
```

### Versioning rules

- `engines.api` pins the **plugin API major version**. The host supports the current major and one previous major (with deprecation warnings).
- The host refuses to load a plugin whose `engines.atomo` range excludes the running app version, and surfaces why.

---

## 4. Runtime Model

### 4.1 UI plugins (webview, React)

- **Loading.** UI entries are ESM modules served through a custom `plugin://<plugin-id>/<path>` protocol registered in Tauri. The webview's import map aliases `react`, `react-dom`, `react/jsx-runtime`, and `@atomo/sdk` to the shell's copies, so plugins are built with those as externals — **one React instance for the whole app**, hooks and context work across the boundary.
- **Entry contract.** The module default-exports an activate function:

```ts
import type { PluginContext } from "@atomo/sdk";

export default async function activate(ctx: PluginContext): Promise<void | Deactivate> {
  ctx.viewers.register("com.example.markdown-viewer.preview", MarkdownPreview);
  ctx.commands.register("markdown.exportPdf", exportPdf);
  return () => { /* optional cleanup; registrations auto-dispose regardless */ };
}
```

- **Isolation level.** UI plugins run **same-realm** by default: full DX, direct React composition, no serialization at the component boundary. This is a deliberate trade: UI code is not sandboxed from the shell DOM. Compensating controls: (a) all *privileged* operations still go through the SDK → IPC → Permission Broker, and the webview itself has no direct fs/net Tauri capabilities beyond the SDK channel; (b) a strict CSP blocks remote script; (c) the registry/store reviews and signs packages; (d) a future `"ui": { "sandbox": "iframe" }` manifest option will offer an isolated-iframe mode with a postMessage component bridge for untrusted plugins, at reduced DX.
- **Slots.** Plugins never mount into arbitrary DOM. They register components against named **slots** (§5); the shell decides where and when to render them, wrapped in an error boundary per plugin (a crashing plugin component renders a fallback chip, never takes down the shell).

### 4.2 Worker plugins (host-side)

Two executor types behind one interface:

| | WASM (default) | Sidecar |
|---|---|---|
| Runtime | wasmtime, WASI preview 2 component | OS process supervised by the host |
| Language | Rust, Go, C, anything → WASI | anything |
| Sandbox | strong (capability-based host imports) | process-level; requires `process` permission |
| Use for | filesystem providers, metadata extractors, workflow nodes, light conversion | heavy native deps (ffmpeg, libvips), long-lived daemons |

- **Protocol.** All worker communication is **JSON-RPC 2.0**: over host function calls for WASM, over stdio (length-prefixed frames) for sidecars. The Rust worker SDK (`atomo-worker`) and the WASI interface (`atomo.wit`) hide the plumbing; authors implement typed traits.
- **Worker contract.** A worker exposes:
  - `init(manifest, granted_permissions) -> capabilities`
  - Handlers for each contribution it declared (`fs.*` for filesystem providers, `job.run` for converters, `node.execute` for workflow nodes, `watch.*` for watchers).
  - Cooperative cancellation: every long-running call receives a cancellation token and must poll it.
- **Scheduling.** Workers run on the host's job scheduler: bounded concurrency, per-plugin CPU/memory quotas (WASM fuel/epoch interruption; OS limits for sidecars), progress reporting, cancellation, and crash isolation — a panicking worker is restarted with backoff and its in-flight jobs are failed, not the app.

### 4.3 Lifecycle

```
discovered → validated → installed → (permissions granted) → registered
    → [activation event fires] → activating → active
    → deactivated (event-driven or app shutdown) / disabled / uninstalled
```

- **Registered** means contributions are known and visible (menu items, viewer entries, settings sections render from the manifest alone). Code is not loaded.
- **Activation** loads the UI module and/or boots the worker. Activation has a timeout (default 5 s UI / 10 s worker); timeouts mark the plugin errored with a user-visible notice.
- **Deactivation** disposes all SDK registrations automatically (every `register*` call returns a `Disposable` tracked by the plugin's context), then calls the plugin's own cleanup.
- **Hot update:** installing a new version deactivates old, swaps, re-activates. UI-only plugins reload without app restart; filesystem providers require unmounting their mounts first.

---

## 5. Extension Points (`contributes`)

Each subsection shows the manifest fragment and the corresponding SDK surface.

### 5.1 Views (sidebar panels, main-area views, bottom panels)

```jsonc
"contributes": {
  "views": [
    {
      "id": "git-status",
      "title": "Git Status",
      "icon": "assets/git.svg",
      "slot": "sidebar",            // "sidebar" | "main" | "panel" | "inspector"
      "when": "workspace.isGitRepo" // optional context-key expression
    }
  ]
}
```

```ts
ctx.views.register("git-status", GitStatusPanel);
// GitStatusPanel is a plain React component; it reads live app state via SDK hooks:
function GitStatusPanel() {
  const selection = useSelection();          // current selected entries
  const dir = useCurrentDirectory();         // current VFS location
  ...
}
```

**Context-key expressions** (`when` clauses) are a small boolean DSL over shell-provided keys (`selection.count`, `selection.allFiles`, `entry.mime`, `workspace.scheme`, plugin-published keys via `ctx.contextKeys.set()`), evaluated by the shell without running plugin code.

### 5.2 File viewers

The core of "custom UI stuff". A viewer claims files by matcher + priority; the shell picks the highest-priority enabled viewer, with "Open with…" always available.

```jsonc
"fileViewers": [
  {
    "id": "preview",
    "title": "Markdown Preview",
    "matches": [{ "glob": "**/*.{md,markdown}" }, { "mime": "text/markdown" }],
    "priority": 100                // built-in viewers sit at 0–50
  }
]
```

```ts
ctx.viewers.register("preview", ({ file }: ViewerProps) => {
  const content = useFileContent(file.uri, { encoding: "utf-8" }); // SDK hook, streams via VFS
  return <RenderedMarkdown source={content} />;
});
```

`ViewerProps` gives the `FileHandle` (uri, stat, mime), a `save(data)` capability if the viewer declared `"editable": true` and the plugin has write scope, and viewer lifecycle signals (visible/hidden for tab switching).

### 5.3 Commands, menus, keybindings

```jsonc
"commands": [
  { "id": "markdown.exportPdf", "title": "Export as PDF", "category": "Markdown" }
],
"menus": {
  "explorer/context": [
    { "command": "markdown.exportPdf", "when": "entry.ext == 'md'", "group": "3_convert" }
  ],
  "commandPalette": [{ "command": "markdown.exportPdf" }]
},
"keybindings": [
  { "command": "markdown.exportPdf", "key": "cmd+shift+e", "when": "viewer.id == 'preview'" }
]
```

```ts
ctx.commands.register("markdown.exportPdf", async (args) => {
  const files = args?.uris ?? ctx.selection.get().map(e => e.uri);
  await ctx.jobs.run("com.example.markdown-viewer", "export-pdf", { files });
});
ctx.commands.execute("core.reveal", { uri });   // invoke any command, incl. core & other plugins'
```

Commands are the universal verb layer: menus, keybindings, the palette, and workflow "run command" nodes all dispatch through the same registry. Core exposes its own actions as `core.*` commands (navigate, copy, move, trash, newFolder, reveal, openWith, …).

### 5.4 Filesystem providers (worker-side)

The extension point behind "Google Drive mount". A provider implements the VFS trait for a URI scheme.

```jsonc
"filesystems": [
  {
    "scheme": "gdrive",
    "title": "Google Drive",
    "icon": "assets/gdrive.svg",
    "capabilities": ["read", "write", "watch", "trash"],
    "caseSensitive": false,
    "mountable": true              // appears in the "Add location…" UI
  }
]
```

Worker implements (Rust SDK trait; every method receives a cancellation token):

```rust
#[async_trait]
impl FsProvider for GDrive {
    async fn stat(&self, path: &VfsPath) -> Result<Stat>;
    async fn list(&self, path: &VfsPath) -> Result<Vec<DirEntry>>;
    async fn read(&self, path: &VfsPath, range: Option<Range<u64>>) -> Result<ByteStream>;
    async fn write(&self, path: &VfsPath, data: ByteStream, opts: WriteOpts) -> Result<()>;
    async fn delete(&self, path: &VfsPath, opts: DeleteOpts) -> Result<()>;
    async fn rename(&self, from: &VfsPath, to: &VfsPath) -> Result<()>;
    // Optional fast paths; host falls back to read+write streaming across providers:
    async fn copy_within(&self, from: &VfsPath, to: &VfsPath) -> Result<()> { unsupported() }
    async fn watch(&self, path: &VfsPath, sink: EventSink) -> Result<WatchHandle> { unsupported() }
}
```

The host VFS engine handles: URI routing (`gdrive://account-id/path/to/file`), cross-provider copy/move via streaming, unified progress + cancellation, an attribute/thumbnail cache layer, and emitting `fs/*` events so every UI surface updates. Mount configuration (accounts, auth) is provider-defined; OAuth flows use the SDK's `ctx.auth.oauth(...)` helper which opens the system browser and delivers the callback to the worker.

`file://` (local disk) and `archive://` (zip/tar as read-only folder) ship as built-in providers implementing the same trait — the plugin API is not a second-class path.

### 5.5 Jobs & converters (worker-side)

Background work with progress: conversion, batch rename, checksums, indexing.

```jsonc
"jobs": [
  {
    "id": "export-pdf",
    "title": "Export Markdown to PDF",
    "concurrency": 2               // per-plugin parallel job cap
  }
]
```

```rust
impl JobHandler for ExportPdf {
    async fn run(&self, input: Value, ctx: JobCtx) -> Result<Value> {
        let files: Vec<VfsUri> = parse(input)?;
        for (i, uri) in files.iter().enumerate() {
            ctx.check_cancelled()?;
            ctx.progress(i as f32 / files.len() as f32, Some(format!("Converting {uri}")));
            let bytes = ctx.vfs.read_all(uri).await?;     // capability-gated VFS access
            let pdf = render_pdf(&bytes)?;
            ctx.vfs.write_all(&uri.with_extension("pdf"), pdf).await?;
        }
        Ok(json!({ "converted": files.len() }))
    }
}
```

The shell renders all jobs in a unified progress center (pause where supported, cancel, error surfacing). Jobs survive UI reloads; they are host-owned.

### 5.6 File watchers & automation triggers

```jsonc
"watchers": [
  { "id": "auto-organize", "title": "Auto-organize Downloads" }
]
```

A watcher subscribes to VFS change events for user-configured locations (the user picks the watched folders at enable time — the plugin doesn't get ambient watch access) and reacts in its worker: `on_event(FsEvent { kind: Created|Modified|Removed|Renamed, uri, .. })`. Debouncing/coalescing is done by the host Watcher Service. Watchers are also the trigger source for workflows (§5.7).

### 5.7 Workflow nodes

Atomo ships a core workflow builder (trigger → nodes → outputs). Plugins contribute typed nodes:

```jsonc
"workflowNodes": [
  {
    "id": "convert-image",
    "title": "Convert Image",
    "category": "Media",
    "inputs":  [{ "name": "files", "type": "file[]" }],
    "outputs": [{ "name": "converted", "type": "file[]" }],
    "params": {                     // JSON Schema → auto-generated node config UI
      "type": "object",
      "properties": { "format": { "enum": ["webp", "png", "jpeg"] } }
    }
  }
]
```

Worker-side: `node.execute(node_id, inputs, params, ctx) -> outputs`. The workflow engine (host core) handles graph execution, fan-out over `file[]`, per-node retries, and dry-run. A node with `"ui": "config"` may also register a custom React config panel replacing the schema-generated one.

### 5.8 Themes

```jsonc
"themes": [
  { "id": "nord", "title": "Nord", "type": "dark", "tokens": "themes/nord.json" }
]
```

Token files set the shell's design-token CSS variables (`--atomo-bg`, `--atomo-fg`, `--atomo-accent`, spacing/radius/typography scales — full token list published with the SDK). Because all core UI and well-behaved plugin UI style via tokens, themes apply globally with zero plugin code. Optional `"css"` field for additional stylesheet (scoped review flag in the store).

### 5.9 Settings

`settingsSchema` in the manifest (JSON Schema + `x-atomo` UI hints) auto-generates a section in the app settings UI. Values are stored by the host per-plugin, live-broadcast on change:

```ts
const fontSize = useSetting<number>("preview.fontSize");         // UI hook, re-renders on change
```
```rust
let v = ctx.settings.get("quality").await?;                       // worker side
ctx.settings.on_change(|key, value| { ... });
```

### 5.10 Metadata providers & custom columns (statistics plugins)

```jsonc
"metadata": [
  {
    "id": "image-dims",
    "title": "Image Dimensions",
    "matches": [{ "mime": "image/*" }],
    "fields": [
      { "key": "width",  "title": "Width",  "type": "number", "column": true },
      { "key": "height", "title": "Height", "type": "number", "column": true }
    ]
  }
]
```

Worker implements `metadata.extract(uri) -> Map<key, value>`. The host indexes results (persistent cache keyed by uri+mtime), exposes them as sortable list-view columns, to search filters, and to the stats/inspector panel. A statistics *view* plugin can then aggregate via `ctx.index.query(...)`.

### 5.11 Status bar, quick actions, panels

```jsonc
"statusBar": [{ "id": "disk-usage", "alignment": "right", "priority": 10 }]
```

Status bar items are React components (usually text/icon-sized); same registration pattern as views.

---

## 6. Frontend SDK (`@atomo/sdk`)

Single typed package; the import-map alias guarantees plugins use the shell's instance.

```ts
interface PluginContext {
  readonly plugin: { id: string; version: string; dataDir: VfsUri };

  // registration (all return Disposable, auto-disposed on deactivate)
  views: ViewRegistry;
  viewers: ViewerRegistry;
  commands: CommandRegistry;
  statusBar: StatusBarRegistry;
  workflowNodes: NodeUiRegistry;          // custom config panels
  contextKeys: ContextKeyStore;

  // app services (capability-gated at the IPC boundary)
  vfs: VfsClient;                          // stat/list/read/write/copy/move/trash, streaming
  selection: SelectionService;             // get/observe/set current selection
  navigation: NavigationService;           // current dir, open, reveal, history
  jobs: JobsClient;                        // run/observe/cancel this plugin's jobs
  events: EventBus;                        // typed pub/sub (see §7)
  settings: SettingsClient;
  clipboard: ClipboardClient;
  notifications: NotificationsClient;      // toasts, alerts, progress toasts
  dialogs: DialogService;                  // confirm/prompt/pick-file (shell-rendered)
  index: IndexClient;                      // query metadata/search index
  auth: AuthHelper;                        // OAuth device/browser flows
  storage: KVStorage;                      // plugin-scoped persistent KV
}
```

React hooks mirror the observable services: `useSelection`, `useCurrentDirectory`, `useFileContent`, `useSetting`, `useJob`, `useEvent`, `useContextKey`, `useTheme`. All hooks are subscription-based (no polling) and safe under React 19 concurrent rendering.

**Component kit.** `@atomo/ui` exports the shell's primitives (Button, List, VirtualizedTable, Toolbar, Breadcrumbs, Icon, EmptyState…) so plugin UI matches the app and themes automatically. Using it is recommended, not required.

---

## 7. Events

Typed, namespaced pub/sub bridged across UI ↔ host ↔ workers:

| Topic | Examples |
|---|---|
| `fs/*` | `fs/created`, `fs/modified`, `fs/removed`, `fs/renamed`, `fs/mounted` |
| `nav/*` | `nav/directory-changed`, `nav/tab-opened` |
| `selection/changed` | current selection delta |
| `job/*` | `job/started`, `job/progress`, `job/completed`, `job/failed` |
| `plugin/*` | `plugin/activated`, `plugin/settings-changed` |
| `plugin:<id>/*` | plugin-defined custom topics (publish requires ownership; subscribe is open) |

Rules: events are **facts, not commands** (side-effects go through commands/jobs); payloads are JSON-serializable and versioned with the API; host coalesces high-frequency fs events before fan-out.

---

## 8. Permissions & Security

### Scopes

| Type | Grants | Notes |
|---|---|---|
| `fs` | VFS access: `{"scope": "workspace" \| "mounts" \| {"path": "..."}\, "access": "read" \| "readwrite"}` | plugin-data dir is always allowed |
| `net` | outbound HTTP(S) to listed hosts (wildcards per-label) | enforced in host; workers have no raw sockets |
| `process` | run bundled sidecar binaries | required for `"type": "sidecar"` |
| `clipboard` | read and/or write | |
| `notifications` | system notifications | toasts inside the app are free |
| `index` | query the global metadata/search index | writing own metadata is free |
| `shell-open` | open URLs/files in external apps | |

### Enforcement model

- The **webview holds no ambient Tauri capabilities** except the single SDK IPC channel. Every SDK call carries the calling plugin's identity (contexts are handed to plugins at activation and bound to their channel); the Permission Broker checks the grant table per call.
- WASM workers only receive host imports for granted scopes — ungrated capabilities are absent, not just denied.
- Sidecars run with inherited-but-restricted environment; their fs/net access is *not* fully mediated (OS process), which is why `process` is flagged as an elevated permission in the install dialog.
- Install dialog lists permissions in human terms; users can revoke any scope later (plugin gets `plugin/permissions-changed` and typically deactivates the affected feature).
- Distribution channel signs packages; unsigned/dev plugins load only in dev mode or behind an explicit "developer mode" toggle.

---

## 9. Developer Experience

### Scaffolding & building

```bash
pnpm create atomo-plugin            # interactive: name, UI/worker/both, TS/Rust
cd my-plugin
pnpm dev                            # builds, serves with HMR, prints dev token
pnpm build && pnpm pack             # produces my-plugin-1.0.0.atomoplugin
```

The template ships a Vite config with the correct externals (`react`, `react-dom`, `@atomo/sdk`), the manifest schema wired for editor validation, and (for workers) a `cargo component` setup targeting the published `atomo.wit` world.

### Dev mode

`atomo --dev-plugin http://localhost:5173` (or the in-app "Load dev plugin…" toggle):

- UI entry is loaded from the dev server → **full Vite HMR inside the running app**.
- Worker WASM is watched and hot-swapped (worker restarts, registrations rebind).
- Permission prompts are auto-granted with a persistent "DEV" badge in the UI.
- The plugin devtools panel shows the plugin's IPC traffic, event subscriptions, activation timings, and thrown errors.

### Testing

- `@atomo/sdk/testing` provides an in-memory host: mock VFS (seed a directory tree), mock selection/navigation, command dispatch — run viewer/view components under Vitest + Testing Library without Tauri.
- `atomo-worker-test` (Rust) runs a worker against an in-memory VFS and asserts on job outputs/progress/events.

---

## 10. Host Implementation Layout (proposed)

```
src-tauri/src/
├── main.rs / lib.rs
├── vfs/            # engine, uri, traits, local + archive providers, cache
├── plugins/        # registry, manifest (schema + validation), lifecycle, installer
├── workers/        # wasm_host (wasmtime), sidecar_host, jsonrpc, quotas
├── jobs/           # scheduler, progress, cancellation
├── watch/          # watcher service (notify + provider watch bridging), debounce
├── events/         # bus + IPC fan-out
├── permissions/    # broker, grant store, scope matching
├── index/          # metadata store (sqlite), query API
└── ipc/            # typed command surface for the SDK channel

src/                # shell (React)
├── shell/          # layout, tabs, panes, sidebar, statusbar, palette, settings UI
├── registry/       # UI extension registry, slots, when-clause evaluator
├── runtime/        # plugin loader (import map, plugin:// fetch, error boundaries)
├── sdk/            # @atomo/sdk implementation (published from here)
└── ui/             # @atomo/ui component kit + tokens

packages/
├── sdk/            # published TS types + client
├── ui/             # component kit
├── create-plugin/  # scaffolder
└── wit/            # atomo.wit world for worker authors
```

### Build order (suggested milestones)

1. **VFS core + local provider + shell browsing** — no plugins yet, but all fs access already routed through VFS and the event bus.
2. **Manifest, registry, UI runtime** — load a dev UI plugin; slots, commands, viewers, error boundaries, import map.
3. **Permission broker + settings + themes** — the "safe" contribution set.
4. **Worker host (WASM) + jobs + watcher service** — converters, metadata providers.
5. **Filesystem provider API** — port `archive://` to it as the proving ground, then mounts UI.
6. **Sidecars, workflow engine, index/columns, store/signing.**

---

## 11. API Stability & Error Handling

- SDK follows semver against `engines.api`. Experimental surfaces ship under `ctx.experimental.*` and may break between minors; nothing else may.
- Every host-crossing call returns typed errors: `PermissionDenied { scope }`, `NotSupported { capability }`, `NotFound`, `Cancelled`, `ProviderError { code, message }`. SDK never rejects with bare strings.
- Plugin faults are contained and attributed: UI errors → per-plugin error boundary + devtools log; worker crashes → restart with backoff, jobs failed with the plugin named; repeated crash loops → auto-disable with user notice.
```
