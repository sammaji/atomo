# Atomo

A plugin-first desktop file manager on Rust, Tauri 2 and React. The kernel knows
nothing about files: listing, file operations, thumbnails, previews and the whole UI
are plugins. Third-party plugins run sandboxed (WASM backends on Wasmtime, frontends
in isolated frames) behind a capability broker with consent prompts.

**Write a plugin:** [`docs/plugin-guide.md`](docs/plugin-guide.md).

## Run it

Prerequisites: Rust (stable), Node 22, pnpm 10, and the
[Tauri 2 system prerequisites](https://v2.tauri.app/start/prerequisites/).

```sh
pnpm install
pnpm dev          # the app, with the shell's dev server and hot reload
pnpm build        # a release bundle (tauri build)
```

A release binary without bundling:

```sh
pnpm --dir packages/shell build
cargo build --release -p atomo-app --features custom-protocol
./target/release/atomo
```

Flags: `--safe-mode` starts with first-party plugins only; `--dev-plugins DIR` loads
unpacked plugins (see below).

## Test

```sh
pnpm test         # cargo test --workspace, then every package's tests
pnpm check        # kernel-stays-Tauri-free check + TypeScript typecheck
cargo fmt --all --check
cargo clippy --workspace --all-targets
```

`cargo test` also regenerates checked-in TypeScript: the protocol types in
`packages/shell/src/protocol/generated/` (from `atomo-protocol` and `atomo-kernel`, via
ts-rs) and the WIT types in `packages/sdk/src/wit/` (`atomo-wit-ts`, whose test fails
when the committed copy was stale). Commit them with the change that caused them; CI
checks both. The WASM conformance kits (container, thumbnailer) and the VFS
provider kit run as ordinary tests against the first-party plugins.

## Develop plugins

`atomo --dev-plugins DIR` (repeatable; or `ATOMO_DEV_PLUGINS=dir1:dir2`) loads
unpacked plugins at the `dev` tier, either `DIR` itself or each subdirectory holding an
`atomo-plugin.json`. They hot-reload when their manifest, `frontend/*.js` or
`backend/*.wasm` change; rebuilding those from sources is the plugin's own build's job.
With `pnpm dev`, use the variable: `ATOMO_DEV_PLUGINS=path/to/plugin pnpm dev`.

- Sandboxed frontends are bundled with `node packages/sdk/build/bundle-sandbox.mjs
  src/index.tsx frontend/index.js`; see `samples/hello-sandbox` and `docs/plugin-guide.md`.
- Plugins work on canonical URIs through broker-checked APIs (`ctx.vfs`, `ctx.exec`,
  `ctx.auth`), can open their own tabs (also on a file or folder the user handed them), and
  render with `@atomo/ui`, including a code editor, Markdown, treemap/sunburst charts and a
  diff view. VFS providers from plugins (e.g. `gdrive`) appear under Locations.
- WASM backends need `rustup target add wasm32-wasip2`; the Rust guest SDK is
  `crates/atomo-plugin`, the API is the WIT in `wit/`.
- First-party WASM plugins are rebuilt with `scripts/build-wasm-plugins.sh`; their
  components are committed so the app builds without a WASM toolchain.

Every plugin can declare settings in its manifest; the Settings page shows them, and
saving restarts the plugin so it picks them up.

## Example plugins

`examples/` holds five plugins that exercise the plugin system the way a third party
would. They are not part of the app; load them with `atomo --dev-plugins examples` after
building them (see [`examples/README.md`](examples/README.md)).

## Layout

```
crates/
  atomo-kernel/        microkernel: registry, lifecycle, commands, events, settings, storage, capability broker (no Tauri)
  atomo-manifest/      the atomo-plugin.json model and its validation
  atomo-protocol/      internal kernel <-> shell types and the binary row encoding
  atomo-when/          when-clause engine (+ atomo-when-wasm, its build for the shell)
  atomo-runtime-wasm/  the Wasmtime runtime host, component checks, conformance kits
  atomo-plugin/        Rust guest SDK for WASM plugins
  atomo-wit-ts/        WIT -> TypeScript generator (run by its test)
  atomo-app/           the Tauri binary: four IPC commands, byte protocols, dev hot reload
plugins/               every feature; native ones are Rust crates, WASM ones have a guest/
                       crate, frontend ones an atomo-plugin.json and frontend/
packages/
  shell/               boot, plugin host, context keys, commands, keybindings, menus, slots
  sdk/                 @atomo/sdk, the frontend plugin API
  ui/                  @atomo/ui, the host component library
  when/                @atomo/when, the when engine as WASM
wit/                   the public backend plugin API
samples/               sandboxed sample plugins
examples/              example plugins (not shipped): disk analyzer, Google Drive, Markdown editor, Git
scripts/               check-deps.sh, build-wasm-plugins.sh
```
