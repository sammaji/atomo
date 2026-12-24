# VFS Core — Implementation Plan

**Milestone:** 1 of the Atomo roadmap (see `plugin-spec.md` §10)
**Deliverable:** A working Virtual File System engine in the Rust host, a local-disk provider, an in-memory provider, an event pipeline to the webview, a typed TypeScript client, and a minimal browsing UI that proves the whole path works end-to-end.
**Executor:** This document is written to be handed to an implementation agent. Everything needed is specified here; `plugin-spec.md` is background reading, not a dependency.

---

## 1. Context

- Repo: `atomo/` is a fresh Tauri 2 app — React 19 + Vite + TypeScript frontend in `src/`, Rust backend in `src-tauri/`. Package manager is **pnpm**. No application code exists yet beyond the Tauri template.
- Architectural rule this milestone establishes: **the UI never touches the filesystem directly.** No `@tauri-apps/plugin-fs`, no ad-hoc fs commands. Every file operation goes through the VFS engine so that remote filesystems (Google Drive, archives) can later be added as plugins without touching UI code.
- Everything here is host-core code. The plugin system itself (manifests, WASM workers) is **out of scope**; but the `FsProvider` trait defined here is the exact trait plugin providers will implement later, so its shape matters more than its two initial implementations.

### Non-goals (do not build these now)

- Archive provider, remote providers, mounts UI
- Job scheduler / persistent job queue (a minimal cancellation registry is in scope; see §6)
- Metadata index, thumbnails, search
- Plugin loading of any kind
- Polished UI — the frontend piece is a functional smoke-test surface, not the final shell

---

## 2. Dependencies

`src-tauri/Cargo.toml` — add:

```toml
[dependencies]
tokio = { version = "1", features = ["full"] }
tokio-util = { version = "0.7", features = ["io"] }   # CancellationToken
async-trait = "0.1"
thiserror = "2"
futures = "0.3"
bytes = "1"
percent-encoding = "2"
notify = "8"
trash = "5"
uuid = { version = "1", features = ["v4", "serde"] }
mime_guess = "2"

[dev-dependencies]
tempfile = "3"
```

Frontend: no new runtime deps (`@tauri-apps/api` is already present).

If a listed crate version doesn't resolve, use the latest compatible major — pin whatever `cargo add <crate>` picks.

---

## 3. Module Layout

```
src-tauri/src/
├── lib.rs              # tauri::Builder wiring: state, commands, vfs:// protocol
├── vfs/
│   ├── mod.rs
│   ├── uri.rs          # VfsUri
│   ├── types.rs        # Stat, DirEntry, FileType, ProviderCaps, opts structs
│   ├── error.rs        # VfsError + IPC serialization
│   ├── provider.rs     # FsProvider trait, ByteStream, EventSink
│   ├── engine.rs       # VfsEngine: registry, routing, cross-provider ops
│   ├── ops.rs          # operation registry: op ids, cancellation, progress
│   ├── local.rs        # LocalProvider (file://)
│   ├── mem.rs          # MemProvider (mem://) — tests + future SDK test host
│   └── watch.rs        # watch session management + debounce
├── events/
│   ├── mod.rs          # EventBus: typed topics, webview fan-out, coalescing
└── ipc/
    ├── mod.rs
    └── vfs_commands.rs # #[tauri::command] surface + vfs:// protocol handler

src/
├── lib/vfs/
│   ├── types.ts        # mirrors Rust types (hand-written, kept in sync)
│   ├── client.ts       # invoke wrappers, typed errors
│   ├── events.ts       # subscribe to fs events
│   └── index.ts
├── components/browser/ # minimal smoke-test UI (§8)
└── App.tsx             # replaced with the browser
```

---

## 4. Core Types & Contracts

### 4.1 `VfsUri` (`vfs/uri.rs`)

Canonical form: `scheme://authority/path` — e.g. `file:///Users/x/doc.md`, `mem://test/a/b`.

Rules (enforce in the constructor; store normalized):

- `scheme`: `[a-z][a-z0-9+-]*`, lowercased on parse.
- `authority`: opaque string, may be empty (it is empty for `file`). Later used for account/mount ids (`gdrive://acct-123/...`).
- `path`: always starts with `/`; segments are percent-decoded in memory and percent-encoded only in `to_string()`; no empty segments, no `.` or `..` (normalize `..` by rejecting — not resolving — so traversal can't smuggle past scope checks later); trailing slash stripped (root stays `/`).
- Windows local paths map as `file:///C:/Users/...` (drive letter as first segment). Conversions `VfsUri::from_local_path(&Path)` / `to_local_path()` must round-trip on Windows and Unix; `to_local_path()` errors for non-`file` schemes.

API (all cheap, no I/O):

```rust
impl VfsUri {
    pub fn parse(s: &str) -> Result<Self, VfsError>;               // InvalidUri on violation
    pub fn from_local_path(p: &Path) -> Result<Self, VfsError>;
    pub fn to_local_path(&self) -> Result<PathBuf, VfsError>;
    pub fn scheme(&self) -> &str;
    pub fn authority(&self) -> &str;
    pub fn path(&self) -> &str;                                     // decoded, joined with '/'
    pub fn segments(&self) -> impl Iterator<Item = &str>;
    pub fn name(&self) -> Option<&str>;                             // last segment
    pub fn parent(&self) -> Option<VfsUri>;
    pub fn join(&self, segment: &str) -> Result<VfsUri, VfsError>;  // rejects '/', '..', empty
    pub fn with_name(&self, name: &str) -> Result<VfsUri, VfsError>;
    pub fn is_ancestor_of(&self, other: &VfsUri) -> bool;           // segment-wise, not string prefix
}
```

Implements `Display`, `Serialize`/`Deserialize` (as the canonical string), `Eq`, `Hash`, `Ord`, `Clone`.

`is_ancestor_of` must be segment-wise: `file:///a/b` is NOT an ancestor of `file:///a/bc`.

### 4.2 Data types (`vfs/types.rs`)

All types `Serialize + Deserialize + Clone + Debug`, camelCase via `#[serde(rename_all = "camelCase")]` — these cross the IPC boundary verbatim.

```rust
pub enum FileType { File, Directory, Symlink }

pub struct Stat {
    pub file_type: FileType,
    pub size: u64,                      // 0 for directories
    pub modified_ms: Option<u64>,       // epoch millis; None if unavailable
    pub created_ms: Option<u64>,
    pub readonly: bool,
    pub symlink_target: Option<String>, // set when file_type == Symlink
}

pub struct DirEntry {
    pub uri: VfsUri,
    pub name: String,
    pub file_type: FileType,            // symlinks reported as Symlink (lstat semantics)
    pub size: u64,
    pub modified_ms: Option<u64>,
    pub hidden: bool,                   // dotfile on unix; FILE_ATTRIBUTE_HIDDEN on windows
    pub mime: Option<String>,           // mime_guess by extension, files only
}

bitflags-style (plain bool struct is fine):
pub struct ProviderCaps {
    pub read: bool, pub write: bool, pub watch: bool,
    pub trash: bool, pub copy_within: bool, pub case_sensitive: bool,
}

pub struct WriteOpts { pub overwrite: bool, pub create_parents: bool }
pub struct DeleteOpts { pub recursive: bool, pub use_trash: bool }
pub struct CopyOpts { pub overwrite: bool }
pub struct ListOpts { pub include_hidden: bool }   // filtering is provider-side
```

`stat()` follows symlinks and reports the target (with `symlink_target` set from the link itself when the input was a link — i.e. stat the target, but preserve the fact it came via a link is NOT required for M1; keep it simple: `stat` follows, `list` does not).

### 4.3 Errors (`vfs/error.rs`)

```rust
#[derive(thiserror::Error, Debug)]
pub enum VfsError {
    NotFound(VfsUri),
    AlreadyExists(VfsUri),
    PermissionDenied(VfsUri),
    NotADirectory(VfsUri),
    IsADirectory(VfsUri),
    DirectoryNotEmpty(VfsUri),
    InvalidUri(String),
    NoProvider(String),                          // scheme
    NotSupported { capability: String },
    Cancelled,
    TooLarge { limit: u64 },
    Io { message: String },                      // catch-all with context
    Provider { code: String, message: String },  // provider-defined
}
```

Serializes for IPC as `{ "code": "notFound", "message": "...", "uri": "..." }` — implement `Serialize` manually or via an intermediate struct. **Never** let a bare `io::Error` string cross IPC without mapping: match `io::ErrorKind` → the typed variants (`NotFound`, `PermissionDenied`, `AlreadyExists`, `DirectoryNotEmpty`, …) and only fall back to `Io`.

The TS side defines `class VfsError extends Error { code: VfsErrorCode; uri?: string }` and rethrows every `invoke` rejection through a single `toVfsError()` mapper.

### 4.4 The provider trait (`vfs/provider.rs`)

This is the trait plugin filesystem providers will eventually implement over RPC — keep it free of local-fs assumptions.

```rust
pub type ByteStream = Pin<Box<dyn Stream<Item = Result<Bytes, VfsError>> + Send>>;

#[async_trait]
pub trait FsProvider: Send + Sync + 'static {
    fn scheme(&self) -> &str;
    fn caps(&self) -> ProviderCaps;

    async fn stat(&self, uri: &VfsUri, ct: CancellationToken) -> Result<Stat, VfsError>;
    async fn list(&self, uri: &VfsUri, opts: ListOpts, ct: CancellationToken)
        -> Result<Vec<DirEntry>, VfsError>;
    async fn read(&self, uri: &VfsUri, range: Option<Range<u64>>, ct: CancellationToken)
        -> Result<ByteStream, VfsError>;
    async fn write(&self, uri: &VfsUri, data: ByteStream, opts: WriteOpts, ct: CancellationToken)
        -> Result<(), VfsError>;                  // atomic: temp file + rename where possible
    async fn mkdir(&self, uri: &VfsUri, ct: CancellationToken) -> Result<(), VfsError>;
    async fn delete(&self, uri: &VfsUri, opts: DeleteOpts, ct: CancellationToken)
        -> Result<(), VfsError>;
    async fn rename(&self, from: &VfsUri, to: &VfsUri, overwrite: bool, ct: CancellationToken)
        -> Result<(), VfsError>;                  // same-provider only; engine guards

    // Optional fast path; engine falls back to read+write streaming:
    async fn copy_within(&self, _from: &VfsUri, _to: &VfsUri, _opts: CopyOpts,
        _ct: CancellationToken) -> Result<(), VfsError> {
        Err(VfsError::NotSupported { capability: "copyWithin".into() })
    }

    // Optional; providers that can't watch return NotSupported:
    async fn watch(&self, _uri: &VfsUri, _recursive: bool, _sink: EventSink)
        -> Result<WatchHandle, VfsError> {
        Err(VfsError::NotSupported { capability: "watch".into() })
    }
}

pub type EventSink = tokio::sync::mpsc::Sender<FsEvent>;
pub struct WatchHandle(/* dropping it stops the watch */);
```

`FsEvent` (also crosses IPC):

```rust
pub struct FsEvent {
    pub kind: FsEventKind,       // Created | Modified | Removed | Renamed
    pub uri: VfsUri,
    pub renamed_to: Option<VfsUri>,
}
```

Cancellation contract: providers check `ct.is_cancelled()` at loop boundaries and return `VfsError::Cancelled`; streams stop yielding. No hard requirements on sub-second latency.

---

## 5. Providers

### 5.1 `LocalProvider` (`vfs/local.rs`) — scheme `file`

Backed by `tokio::fs`. Caps: everything true; `case_sensitive` detected per-OS (`cfg!` is fine: false on windows/macos, true elsewhere).

Implementation notes:

- `list`: `read_dir` + `symlink_metadata` per entry (that gives lstat semantics). Tolerate per-entry metadata failures: skip the field, not the entry. Sort is the UI's job — return unsorted.
- `read`: open file, seek if `range`, wrap in a stream of ~256 KiB `Bytes` chunks. Reject `read` on a directory with `IsADirectory`.
- `write`: write to `<dir>/.atomo-tmp-<uuid>` in the destination directory, fsync, then `rename` into place. On `overwrite: false`, fail with `AlreadyExists` if target exists (check via `OpenOptions::create_new` on the final rename path is racy — acceptable: check-then-rename, document the race). `create_parents` → `create_dir_all` first.
- `delete`: `use_trash: true` → `trash::delete` (run via `spawn_blocking`; the trash crate is sync). `use_trash: false` → `remove_file` / `remove_dir` / `remove_dir_all` per `recursive`. Non-recursive delete of a non-empty dir must surface `DirectoryNotEmpty`.
- `rename`: `tokio::fs::rename`; on cross-device error (`ErrorKind::CrossesDevices`, or raw os error EXDEV/17-on-linux — match both), fall back to copy+delete **only for files**; for directories return `Io` with a clear message (engine-level recursive move handles that path in §6).
- `copy_within`: `tokio::fs::copy` for files; recursive walk for directories with cancellation checks between entries.
- `watch`: one `notify::RecommendedWatcher` per watch session (simple, fine for M1). Translate notify event kinds → `FsEvent`; on translation ambiguity (notify's rename events are platform-messy) emit `Removed`+`Created` rather than guessing pairs. Forward into the `EventSink`; the debounce lives in `watch.rs`, not here.

### 5.2 `MemProvider` (`vfs/mem.rs`) — scheme `mem`

In-memory tree behind `RwLock<HashMap<...>>` or a node tree — author's choice. Full caps except `trash: false`. Purpose: engine unit tests (especially cross-provider copy) without touching disk, and later reuse in the SDK test host. Ship it in the binary (it's tiny); register it only in debug builds and tests (`#[cfg(debug_assertions)]` in `lib.rs` wiring).

Implement `watch` for MemProvider by emitting events on every mutation — this makes event-pipeline tests deterministic.

---

## 6. Engine & Operations

### 6.1 `VfsEngine` (`vfs/engine.rs`)

```rust
pub struct VfsEngine {
    providers: RwLock<HashMap<String, Arc<dyn FsProvider>>>,
    ops: OpRegistry,
    events: EventBus,     // handle/clone
}
```

- `register_provider(Arc<dyn FsProvider>)`, `provider_for(&VfsUri) -> Result<Arc<dyn FsProvider>>` (→ `NoProvider`).
- Thin pass-throughs for `stat/list/read/mkdir/delete/rename/write` that (a) route by scheme, (b) emit `FsEvent`s on successful mutations (`Created` for mkdir/write-new, `Modified` for write-existing, `Removed` for delete, `Renamed` for rename). Determining write-new vs write-existing: stat before write; if that's awkward, always emit `Modified` and additionally `Created` when prior stat said NotFound. Provider `watch` events and engine-emitted events both flow into the same bus; the UI tolerates duplicates (coalescer collapses most).
- `copy(sources: Vec<VfsUri>, dest_dir: VfsUri, opts, op)` and `move_(...)`:
  - Same provider + `caps().copy_within` → delegate per source.
  - Otherwise: recursive walk (`stat`/`list`), `mkdir` on the target, stream `read` → `write` per file.
  - `move_`: same-provider → `rename` per source (with the file-level EXDEV fallback inside the provider); cross-provider → copy then delete source (delete only after that source's copy fully succeeded).
  - Name collision: with `overwrite: false`, fail that source with `AlreadyExists` and continue remaining sources; collect per-source results. Copy *into* dest dir: `dest_dir.join(source.name())`.
  - Copying a directory into itself (`src.is_ancestor_of(dst)`) → reject up front with `InvalidUri`-style message (add a dedicated `VfsError::InvalidTarget(String)` variant if cleaner).
  - Progress: before starting, compute totals (file count + byte sum via walk); then report via the op (see below) after each chunk/file. Two-pass walk is acceptable at this scale.

### 6.2 Operation registry (`vfs/ops.rs`)

Minimal precursor of the milestone-4 job scheduler — keep it under ~150 lines.

```rust
pub struct OpRegistry { inner: Mutex<HashMap<Uuid, CancellationToken>> }

pub struct OpCtx {
    pub id: Uuid,
    pub ct: CancellationToken,
    progress: Box<dyn Fn(OpProgress) + Send + Sync>,   // wired to a tauri Channel
}

pub struct OpProgress {
    pub op_id: Uuid,
    pub done_bytes: u64, pub total_bytes: u64,
    pub done_files: u64, pub total_files: u64,
    pub current: Option<VfsUri>,
}
```

- Client generates the `op_id` (UUID v4) and passes it with the command; registry inserts on start, removes on completion (use a guard so panics clean up).
- `vfs_cancel_op(op_id)` cancels the token; the operation returns `VfsError::Cancelled`. Cancelling an unknown/finished op is a silent no-op, not an error.
- Throttle progress emission: at most ~30 msg/s (emit when ≥64 KiB or ≥100 ms since last).
- Every command that takes an `op_id` (copy, move, delete-recursive, write) is cancellable; quick ops (stat, list) are not registered.

---

## 7. Events & IPC

### 7.1 `EventBus` (`events/mod.rs`)

For M1 the bus does exactly one thing well: deliver `FsEvent`s to the webview, coalesced.

- Internal: `tokio::sync::mpsc` in, batching task, `AppHandle::emit("atomo://fs", batch)` out.
- Coalescing: buffer for 50 ms after first event; within a batch, collapse duplicate `(kind, uri)`; `Removed` after `Created` for the same uri within one window cancels both to a single `Removed` — **don't** over-engineer: dedupe + batch is enough, full state-machine coalescing is not required.
- Payload: `FsEvent[]` (an array per emission). Cap batch at 500 events; if a window exceeds it, emit an overflow marker event `{ kind: "overflow", uri: <watched root> }` — the UI treats overflow as "refresh this directory". Add `Overflow` to `FsEventKind` for this.
- Keep the API narrow (`bus.emit_fs(event)`) but put it in `events/`, not inside `vfs/` — milestone 2+ will add more topics.

### 7.2 Watch sessions (`vfs/watch.rs`)

- `vfs_watch(uri, recursive) -> watch_id (uuid)`: engine routes to provider `watch`, stores the `WatchHandle` in a session map, pipes the provider's `EventSink` receiver → EventBus.
- `vfs_unwatch(watch_id)`: drop the handle. Also drop all sessions on window destroy (hook `tauri::WindowEvent::Destroyed`).
- Duplicate watches on the same uri are allowed (each is its own session); the coalescer absorbs duplicate events.

### 7.3 Tauri command surface (`ipc/vfs_commands.rs`)

All commands are `async`, take `State<'_, Arc<VfsEngine>>`, return `Result<T, VfsError>` (VfsError implements the serialization from §4.3). Names are stable API for the future SDK — choose once:

```
vfs_stat(uri) -> Stat
vfs_list(uri, opts) -> Vec<DirEntry>
vfs_read(uri, range?, max_size?) -> Vec<u8>            // guarded: default max 16 MiB → TooLarge
vfs_write(uri, data: Vec<u8>, opts) -> ()              // small writes; big writes come later via sessions
vfs_mkdir(uri) -> ()
vfs_delete(uris: Vec<VfsUri>, opts, op_id) -> Vec<PerSourceResult>
vfs_rename(from, to, overwrite) -> ()
vfs_copy(sources, dest_dir, opts, op_id, on_progress: Channel<OpProgress>) -> Vec<PerSourceResult>
vfs_move(sources, dest_dir, opts, op_id, on_progress: Channel<OpProgress>) -> Vec<PerSourceResult>
vfs_cancel_op(op_id) -> ()
vfs_watch(uri, recursive) -> Uuid
vfs_unwatch(watch_id) -> ()
vfs_home_dir() -> VfsUri                               // dirs::home_dir as file:// uri (add `dirs` crate)
```

`PerSourceResult = { source: VfsUri, ok: bool, error?: VfsError }`.

`on_progress` uses `tauri::ipc::Channel<OpProgress>`.

### 7.4 `vfs://` content protocol

For efficient binary content (image/video viewers later; also proves the streaming path), register a custom URI scheme in `lib.rs` via `register_asynchronous_uri_scheme_protocol("vfs", ...)`:

- Request path encodes the target: `vfs://localhost/<percent-encoded canonical VfsUri>`. (WebView2 requires an authority — use the `http`-like form `https://vfs.localhost/...`? No: Tauri normalizes scheme protocols per-platform; use Tauri's standard pattern and document the final URL shape in `client.ts`'s `contentUrl(uri)` helper so the frontend never hand-builds it.)
- Support `Range` request headers (single range) → 206 responses; set `Content-Type` from `mime_guess`, `Accept-Ranges: bytes`, `Content-Length`.
- Errors map to 404 (NotFound) / 403 (PermissionDenied) / 500.
- Route through `engine.read` like every other access — no direct fs.

Also update `tauri.conf.json` CSP to allow the scheme (`"csp": "default-src 'self'; img-src 'self' vfs: data:; media-src vfs:; connect-src 'self' ipc: http://ipc.localhost"` — verify the exact ipc origins Tauri 2 needs in dev and adjust; do not ship `csp: null`).

### 7.5 Wiring (`lib.rs`)

```rust
let engine = Arc::new(VfsEngine::new(event_bus_handle));
engine.register_provider(Arc::new(LocalProvider::new()));
#[cfg(debug_assertions)] engine.register_provider(Arc::new(MemProvider::new()));

tauri::Builder::default()
    .manage(engine)
    .setup(/* start EventBus batching task with app handle */)
    .register_asynchronous_uri_scheme_protocol("vfs", ...)
    .invoke_handler(tauri::generate_handler![ /* all vfs_* commands */ ])
```

---

## 8. Frontend

### 8.1 Typed client (`src/lib/vfs/`)

- `types.ts`: `VfsUri` is a branded string (`type VfsUri = string & { __vfs: true }`) plus pure helpers `parseUri/joinUri/parentUri/uriName` mirroring the Rust rules (only what the UI needs: name, parent, join). `Stat`, `DirEntry`, `FsEvent`, `OpProgress`, opts types, `VfsErrorCode` union — field names must match the Rust camelCase serialization exactly.
- `client.ts`: one function per command, e.g. `list(uri, opts?): Promise<DirEntry[]>`; every `invoke` wrapped so rejections become `VfsError` instances; `copy/move` accept an `onProgress` callback (wraps `Channel`), return `{ opId, done: Promise<PerSourceResult[]>, cancel(): Promise<void> }` with `opId` generated via `crypto.randomUUID()`. Plus `contentUrl(uri: VfsUri): string` for the `vfs://` protocol.
- `events.ts`: `onFsEvents(cb: (events: FsEvent[]) => void): () => void` wrapping `listen("atomo://fs", ...)`.

### 8.2 Smoke-test browser (`src/components/browser/`, `App.tsx`)

Deliberately minimal, but it must exercise every API:

- Starts at `vfs_home_dir()`. Breadcrumb bar (click to navigate up), entry list (name, type icon, size, modified) sorted directories-first/name-asc in the UI.
- Double-click directory → navigate; double-click image file → render `<img src={contentUrl(uri)}>` in a side pane (proves the protocol + range plumbing).
- Watch the current directory (`vfs_watch` on enter, `vfs_unwatch` on leave); apply incoming `FsEvent`s to the listing live (on `Overflow`, re-`list`).
- Toolbar: New Folder (prompt → `mkdir`), Delete (to trash), Rename (prompt), Copy/Move selected → picks destination via a second prompt of a path, shows a progress bar from `onProgress`, with a working Cancel button.
- Show errors as dismissible banners rendering `VfsError.code + message` (proves error mapping).
- No styling investment beyond readable defaults; no virtualization; single pane.

---

## 9. Implementation Order

Work in this order; each phase compiles, passes its tests, and is committed separately.

| Phase | Contents | Acceptance |
|---|---|---|
| 1 | `uri.rs`, `types.rs`, `error.rs` | `cargo test` green on URI suite (§10.1) |
| 2 | `provider.rs`, `mem.rs` | MemProvider passes the shared provider conformance suite (§10.2) |
| 3 | `local.rs` | LocalProvider passes the same conformance suite against a tempdir, incl. trash + watch |
| 4 | `engine.rs`, `ops.rs` | routing, cross-provider copy mem↔file, cancellation mid-copy, per-source results (§10.3) |
| 5 | `events/`, `watch.rs` | debounced batches observable in a test via a captured emitter (abstract the emit fn so tests can inject a collector) |
| 6 | `ipc/vfs_commands.rs`, `vfs://` protocol, `lib.rs` wiring, CSP | `cargo build` clean; manual: `curl`-equivalent not possible — verify via phase 7 UI |
| 7 | `src/lib/vfs/`, browser UI | `pnpm build` (tsc) clean; manual walkthrough in `pnpm tauri dev` (§10.4) |

Do not reorder 6 before 4/5 — the command surface should wrap finished engine behavior, not drive it.

---

## 10. Testing

### 10.1 URI suite (`uri.rs` tests)

Cover at minimum: parse/display round-trip; scheme case-folding; percent-encoding of spaces/`#`/`%`/unicode in segments; rejection of `..`, empty segment, bad scheme; `join` rejection of `/` and `..`; `parent` at root → `None`; `is_ancestor_of` segment-boundary case (`/a/b` vs `/a/bc`); Windows drive-letter round-trip (`#[cfg(windows)]` where needed, but keep the parser itself platform-independent — `file:///C:/x` must parse everywhere).

### 10.2 Provider conformance suite

Write it **once** as a generic function, run for both providers:

```rust
pub async fn conformance<P: FsProvider>(p: &P, root: &VfsUri) { ... }
```

Cases: mkdir + stat; write new + read back (content equality); write `overwrite:false` on existing → `AlreadyExists`; ranged read (middle 10 bytes of a 100-byte file); list with/without hidden; list on file → `NotADirectory`; read on dir → `IsADirectory`; rename; rename onto existing with `overwrite:false` → `AlreadyExists`; delete non-empty non-recursive → `DirectoryNotEmpty`; recursive delete; stat missing → `NotFound`; cancellation of a large read (pre-cancelled token → `Cancelled`); watch: mutate, assert events arrive (skip via caps check if provider lacks watch). Local-only extras: trash (guard with `#[ignore]` if CI lacks a trash daemon — attempt, and skip-with-message on `trash::Error`), symlink listed as `Symlink`, EXDEV fallback is not unit-testable — leave it.

### 10.3 Engine suite

Cross-provider copy mem→file and file→mem (tree with nested dirs, verify structure + bytes); move deletes source only on success (inject failure by making dest readonly or copying onto an existing file with `overwrite:false` — assert source survives); copy-into-self rejected; per-source partial failure (2 sources, one collides); cancellation mid-copy of a multi-file tree (cancel after first progress callback, assert `Cancelled` and registry cleanup); progress monotonicity and final `done == total` on success.

### 10.4 Manual smoke checklist (dev app)

Browse home → into nested dirs → breadcrumb back. Create folder; rename it; trash it (verify it's in the OS trash). Copy a >100 MB directory within home — progress advances, Cancel stops it and leaves the partial copy (documented behavior). Open a `.png` via the viewer pane. In a terminal, `touch`/`rm` files in the open directory — UI updates within ~1 s. Trigger an error (rename to an existing name) — banner shows a typed code, app stays healthy.

### Gates for done

`cargo test` green; `cargo clippy --all-targets -- -D warnings` clean; `cargo fmt --check` clean; `pnpm build` clean; manual checklist §10.4 passes on the dev machine's OS. Update `README.md` with a short "Architecture: VFS" section linking to this doc and `plugin-spec.md`.

---

## 11. Conventions & Pitfalls

- **Async runtime:** Tauri 2 runs on tokio; never block the async runtime — wrap `trash`, and any sync walks, in `spawn_blocking`.
- **`Send` bounds:** `tauri::command` async fns require `Send` futures; keep `MutexGuard`s out of `.await` spans (use `parking_lot` or scope-drop before awaiting).
- **Path handling:** never convert `VfsUri` → `PathBuf` outside `local.rs`. If you find yourself needing it elsewhere, the abstraction is leaking.
- **Serialization discipline:** every IPC-crossing type gets `rename_all = "camelCase"` and a matching TS type. A mismatch here fails silently as `undefined` fields — double-check `modifiedMs`, `opId`, `fileType`.
- **Event feedback loops:** engine-emitted events + watcher events will double-report mutations done through the app. That's fine (coalescer + idempotent UI application); do not build suppression logic in M1.
- **Large directories:** `list` returns everything (no paging in M1); tested to ~50k entries. Don't add pagination to the trait — if a future provider needs it, that's an API-v2 concern.
- **Don't** add `@tauri-apps/plugin-fs`, don't widen Tauri capabilities in `src-tauri/capabilities/` beyond the defaults — the whole point is that fs access flows through these commands.
