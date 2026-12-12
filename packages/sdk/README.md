# @atomo/sdk

The API of frontend plugin halves. First-party plugins in `plugins/*/frontend`
run **in-realm** (core tier, bundled with the shell, code-split per plugin).
Third-party plugins run the same code in a **sandbox** over a MessagePort
(below). Either way a plugin only sees `PluginContext`, which the host builds
from a `PluginTransport` (`src/plugin.ts`).

New to Atomo plugins? Start with [`docs/plugin-guide.md`](../../docs/plugin-guide.md).

Plugins import only `@atomo/sdk`, `@atomo/ui` and `react`, never shell
internals.

```tsx
import { definePlugin, useSelection } from "@atomo/sdk";
import { PropertyList } from "@atomo/ui";

export default definePlugin({
  activate(ctx) {
    ctx.commands.register("acme.hash.copy", async (_args, { resources }) => { /* … */ });
    ctx.views.register("acme.hash.inspector", () => {
      const selection = useSelection();
      return <PropertyList items={[{ label: "Selected", value: String(selection?.ids.size ?? 0) }]} />;
    });
  },
});
```

## Tabs

The window has one row of tabs. A tab shows a location (through a location
view such as the list or the grid) or a **plugin tab**: a view a plugin
renders, with a title, an icon and a small piece of state that is saved with
the session.

1. Declare the tab type:

   ```json
   "atomo.workbench/tabs": [{ "id": "acme.notes.editor", "title": "Notes", "icon": "pencil" }]
   ```

2. Register its view. It receives `ViewProps` with `slot: "tab"`;
   `tabViewProps(props)` gives `{ tabId, state, active, resource? }`:

   ```tsx
   ctx.views.register("acme.notes.editor", (props) => {
     const tab = tabViewProps(props);
     const file = (tab?.state as { file?: string } | undefined)?.file;
     return <NotesEditor file={file} />;
   });
   ```

3. Open it: `ctx.workbench.openTab({ view: "acme.notes.editor", title: "todo.md", state: { file } })`
   returns the tab ID (or, from anywhere, the command
   `atomo.workbench.openTab { view, state?, title? }`). Opening a tab type
   with the same state again brings the open tab forward. Change the title or
   state later with `ctx.workbench.updateTab(tabId, { title?, icon?, state? })`;
   only the plugin that declared the tab type may. Keep state small and
   JSON-safe (it is persisted; above 64 KB it is dropped).

**A tab on a resource.** `openTab({ view, resource: { uri, access: "read" | "write" } })`
keeps access to `uri` for as long as the tab is open. It is honoured only while a command of
this plugin that the user ran is still executing, for a URI in its `invocation.resources`,
and with no more access than the command's `access` declares (a `write` tab needs a
`selection:write`, `location:write`, … intent); anything else is refused (`forbidden`). The
shell asks the broker (`broker.openResource`), records the grant with the tab and releases it
(`broker.closeResource`) when the tab closes. `resource.granted` turns true when the grant
lands. Grants are never saved: a tab restored with the session has `granted: false`, and the
shell shows a bar above it that runs the tab type's `command` (declare one) on the resource
when the user asks, which reopens the tab with access. Opening the same view on the same
resource again brings the existing tab forward (and grants it if it had lost access).

Plugin tabs stay mounted while another tab is in front, so they keep their
React state; `tabViewProps(props).active` says whether the tab is visible.
While a plugin tab is in front, `ctx.workbench.activePane()` is `null` and the
selection is empty. Location tabs use `ctx.workbench.openTab({ uri })`.
Sandboxed plugins can do all of this through the bridge.

## Settings

Declare settings in the manifest (`contributes.settings`, JSON Schema per
key). They appear on the plugin's page in the Settings tab
(`atomo.settings-ui.show`, ⌘,), generated from the schemas. Users edit,
then **Save**: the kernel validates every value first (nothing is written if
one fails), stores them, emits `settings.changed` for each changed key, and
**reloads the plugin**: its backend (if any) is deactivated and activated
again, the kernel emits `plugin.reloaded {id, reason: "settings"}`, and the
shell restarts the frontend half (its ledger is disposed and `activate` runs
again; a sandbox is recreated) and re-renders its views. So a plugin may read
settings once in `activate`. `ctx.settings.onDidChange` still fires for
single-key writes (`ctx.settings.set`), which do not reload anything.

In dev mode (`--dev-plugins DIR`) a changed bundle or manifest reloads the
plugin the same way (`plugin.reloaded {reason: "dev"}`); state inside the
plugin is lost, settings and storage persist.

## Sandboxed plugins

A plugin whose manifest says `"frontend": { "runtime": "sandbox", "module":
"frontend/index.js" }` runs in a dedicated worker inside an opaque-origin
frame. It has no DOM, no network, no IPC and no app storage. Its UI is a tree
of allowlisted elements that the shell renders with the real `@atomo/ui`
(Remote DOM), and its `ctx` talks to the shell's host bridge over a
`MessagePort`. The source is the same as in-realm; only the bundle differs:

```sh
node packages/sdk/build/bundle-sandbox.mjs src/index.tsx frontend/index.js [--dev]
```

The bundler produces one self-contained ESM file with
`@atomo/sdk` → `@atomo/sdk/sandbox` (the worker runtime) and `@atomo/ui` →
`@atomo/ui/remote` (the remote face). React, `@atomo/ui` and the SDK are
resolved from the SDK's own installation when the plugin has none, and React
is always the SDK's copy, so a plugin outside this workspace builds without
`node_modules`. `frontend.module` must be a `.js` file under `frontend/` (the
only folder the `atomo-plugin://` protocol serves). Sample:
`samples/hello-sandbox` (an inspector section, commands, a plugin tab, and a tab opened on the folder you are in).

What differs in a sandbox:

- **Reads are mirrored.** `settings` (own + public keys only), context keys,
  the workbench model and the registry are kept current by the host; hooks
  work unchanged. `context.evaluate` / `useWhen` answer `false` until the host
  has evaluated a clause once.
- **Files, programs and accounts** go through the bridge to the kernel with the plugin's
  identity bound: `exec.run`, `vfs.stat/list/read/write/diskUsage`,
  `auth.authorize/status/signOut` (and cancelling one's own streams). The broker checks each
  call against the plugin's grants.
- **Writes are async RPCs**, checked by the host bridge (an allowlist) and the
  kernel, which binds the plugin's identity: `commands.register/execute`,
  `settings.set` (own keys), `context.set` (own namespace), `events.*`,
  `storage.*`, `views.register`, `ui.notify/confirm/prompt/quickPick/showForm/withProgress`
  (host-rendered and attributed), `workbench.navigate/openTab/updateTab/activateTab/closeTab/reveal/resolveSelection`
  (`openTab`/`updateTab`/`closeTab` only for the plugin's own tab types, `openTab` with a
  `resource` as above; the new tab's ID arrives with the next workbench update).
- **Not available:** `services`, `listings`, `locationViews`, `slots`,
  `ui.openOverlay`, `ui.showContextMenu`, `kernel`, `shell`, the pane
  (`workbench.activePane()` is `null`); `prompt`'s `validate`.
- **UI vocabulary** (`@atomo/ui/remote`): `Stack`, `Inline`, `ScrollView` (scrolls and fills the rest of its parent), `Split` (two children),
  `Toolbar`, `Text`, `Heading`, `Code`, `Link` (no `href`: `onPress` only), `Badge`, `Kbd`,
  `Icon`, `Divider`, `Button`, `TextField`, `Checkbox`, `Switch`, `Select`, `Banner`,
  `EmptyState`, `Progress`, `Spinner`, `Card`, `PropertyList`, `Tabs`, `Disclosure`,
  `ListBox`, `Tree` (`trailing` is text), `DataTable`, `DataList` (host-virtualized, fed by
  `source: { count, version?, rows(start, end) }`), `CodeEditor`, `Markdown`, `Treemap`,
  `Sunburst`, `DiffView` (see [UI components](#ui-components)). Data props only: no
  `className`, `style`, refs or raw HTML; colors are tokens (`var(--color-…)`). Anything else
  is dropped by the host, which validates every property again (trees are bounded in size and
  depth, table cells are text or numbers).
- **A sandbox that stops answering for 5 s is terminated**; its views show the
  error card until the user retries.

## Files

| File | What |
|---|---|
| `src/types.ts` | `PluginContext` and every API interface (`CommandsApi`, `WorkbenchApi`, `PaneApi`, `ListingHandle`, `UiApi`, …), tab types, `AtomoError` |
| `src/plugin.ts` | `definePlugin`, `PluginTransport`, `createPluginContext`, `toDisposable`, `translate` |
| `src/react.tsx` | Hooks and `PluginContextProvider` |
| `src/contributions.ts` | Types of the workbench/theming/palette/preview contributions |
| `src/selection.ts` | The selection model (stable IDs, anchor, range, toggle, select-all-with-exceptions, `rebase` after Reset) |
| `src/virtual.ts` | Virtual-scroll math for fixed-height rows (incl. lists taller than the browser can lay out) |
| `src/uri.ts`, `src/filetypes.ts`, `src/fuzzy.ts` | URI helpers, extension → type group / labels / sizes, fuzzy matcher |
| `src/system.ts` | `ctx.exec`, `ctx.vfs`, `ctx.auth` over any `SystemPort` (shared by the in-realm host and the sandbox) |
| `src/protocol.ts` | Re-exports of the kernel protocol types generated from Rust into `packages/shell/src/protocol/generated` |
| `src/sandbox/` | `@atomo/sdk/sandbox`: the worker runtime (`startSandbox`, sandbox `definePlugin`), the MessagePort `PluginTransport` and the wire protocol (`@atomo/sdk/sandbox-protocol`) |
| `build/bundle-sandbox.mjs` | The single-file sandbox bundler (esbuild) |
| `src/wit/` | **Generated** TypeScript types of the WIT packages in `wit/`, exported as the `wit` namespace (`wit.core.types.Entry`, `wit.thumbnails.generator.Request`); `cargo test -p atomo-wit-ts` checks they are current |

## `ctx` (the `PluginContext`)

Every registration returns a `Disposable` and is also recorded in the
plugin's ledger; the host disposes whatever is left on deactivation.

| Member | API |
|---|---|
| `ctx.plugin` | `{ id, version, displayName, tier, privileged }` |
| `ctx.env` | `{ platform, homeUri }` |
| `ctx.commands` | `register(id, handler, { resources?: "selection" \| "none" })` — only commands this plugin declared with `"handler": "frontend"` (or private, undeclared `<id>.*` ones); `execute(id, args?, { source?, resources?, reportErrors? })` — routed to a frontend handler (activating its plugin) or the kernel; `source` is honoured only for privileged plugins (trusted chrome acting on a user gesture), everyone else executes as `plugin`; `get(id)`, `all()`, `isEnabled(id)`, `keybindingLabel(id)` |
| `ctx.context` | `get(key)`, `set(key, value)` (own `plugin.<id>.*` namespace; relative keys are prefixed), `onDidChange(keys \| null, fn)`, `evaluate(whenClause)` |
| `ctx.settings` | `get(key)`, `set(key, value \| undefined)` (own namespace; privileged: any; no reload), `onDidChange(keys \| null, fn)`, `all()` |
| `ctx.events` | `subscribe(prefixes, fn)`, `publish(topic, payload)` (own `<id>.*` / `<short>.*`) |
| `ctx.storage` | `get(key, { location? })`, `set(key, value \| undefined, { location? })` — global or per-location (canonical URI) |
| `ctx.registry` | `snapshot()`, `onDidChange(fn)`, `contributions(point)` |
| `ctx.services` | `provide(id, impl)` (must be in the manifest's `services.provides`), `get(id)` (activates the provider: `onService:<id>`), `getSync(id)` |
| `ctx.views` | `register(id, Component<ViewProps>)` for declared `atomo.workbench/views`, `atomo.workbench/tabs`, layouts, and `component: true` toolbar items, status bar items and sidebar sections |
| `ctx.locationViews` | `register(id, Component<LocationViewProps>)` for `atomo.workbench/locationViews` |
| `ctx.slots` | `items(slot)`, `onDidChange(fn)`, `<Slot name>`, `<Item item>`, `<TabContent />` (the tab in front) — what layouts render |
| `ctx.workbench` | `getState()` (`{ tabs, activeTabId, parts, locationFocusRequest }`), `onDidChange(fn)`, `activePane()`, `navigate(uri, { newTab?, replace?, select? })`, `openTab({ uri?, background? } \| { view, title?, icon?, state?, background?, resource?: { uri, access } })`, `updateTab(tabId, { title?, icon?, state? })`, `reveal(uri)`, `activateTab(tabId)`, `closeTab(tabId)`, `resolveSelection()` |
| `ctx.listings` | `create()` → a `ListingHandle` (the shell's subscription store over `listing.open`) |
| `ctx.exec` | `run(program, args?, { cwd?, stdin?, timeoutMs?, signal? })` → `{ code, stdout, stderr, timedOut, truncated }` — needs an `exec` permission naming `program`; no shell, verbatim args, minimal environment; aborting `signal` kills it (rejects `cancelled`) |
| `ctx.vfs` | `stat(uri)`, `list(uri, { cursor?, limit? })` → `{ entries, next?, done }`, `listAll(uri)`, `read(uri, { encoding?: "base64" \| "utf8", offset?, length? })` → `{ data?, text?, size, eof, version }`, `readText(uri)` → `{ text, version, size }`, `write(uri, text \| Uint8Array, { expectVersion? })` → `VfsEntry` (atomic; `conflict` when the version moved, `tooLarge` past 16 MiB), `diskUsage(uri, { maxDepth?, minFraction?, signal?, onProgress? })` → `{ root: UsageNode, scanned, bytes, errors, elapsedMs }` — each checked against the plugin's `fs.*` grants |
| `ctx.auth` | `authorize(provider)` → `{ account? }` (only inside a command the user ran), `status(provider)` → `{ signedIn, account? }`, `signOut(provider)` — providers from the plugin's own `atomo.auth/providers` |
| `ctx.ui` | `notify`, `confirm`, `prompt`, `quickPick`, `showForm(schema, opts)`, `withProgress`, `openOverlay(Component, props, opts)` (modal overlays are framed by the host's dialog: render content only, never a `Dialog` of your own; `close()` is passed in), `showContextMenu(menuId, {x, y})` — all host-rendered trusted chrome |
| `ctx.icons` | `forEntry(name, kind)` → `{ icon, color }` from the active icon theme, `version()`, `onDidChange` |
| `ctx.kernel` | `call(method, params)`, `stream(method, params, onEvent)` — core tier only; failures reject with `AtomoError` (`code`, `message`, `data`) |
| `ctx.shell` | `reloadPlugin(id)`, `frontendState(id)`, `onFrontendStateChange` — core tier only |
| `ctx.log`, `ctx.l10n.t("%key%", args)`, `ctx.track(disposable)` | logging, strings, ledger |

**Hooks:** `usePluginContext`, `useSetting(key, fallback)`, `useContextKey(key)`,
`useWhen(clause)`, `useWorkbench(selector, isEqual?)`, `useActiveTab()`,
`useActivePane()`, `useSelection()`, `useListing(listing, selector?)`,
`useListingVersion(listing)`, `useCommand(id)`, `useEvent(prefixes, fn)`,
`useRegistry(selector)`, `useSlotItems(slot)`, `useFileIcons()`,
`useStoreSelector`, `shallowEqual`. All read through
`useSyncExternalStore` with selectors: a change re-renders only its readers.

## Extension points

Owned by `atomo.workbench` (schemas in `plugins/workbench/atomo-plugin.json`):

| Point | Policy | Value |
|---|---|---|
| `layouts` | exclusive (`workbench.layout`) | `[{ id, title, description? }]` — component registered under `id` |
| `views` | all | `[{ id, title, slot, when?, icon?, order? }]` — slots: `sidebar.primary`, `inspector`, `panel`, or any slot a layout renders |
| `tabs` | all | `[{ id, title, icon?, when?, command? }]` — plugin tab types, view registered under `id`; `command` reopens one on its resource |
| `locationViews` | all (per tab) | `[{ id, title, icon?, mode?, when?, order? }]` — `mode` is `pane.viewMode` |
| `menus` | all | `{ "<menuId>": [{ command \| submenu+title, title?, icon?, group?, order?, when?, args? }] }` |
| `keybindings` | all (later wins) | `[{ command, key?, mac?, win?, linux?, when?, args? }]` (`cmd` = ⌘, `mod` = ⌘/Ctrl, chords `ctrl+k ctrl+s`) |
| `keymaps` | exclusive (`workbench.keymap`) | `[{ id, label, extends?, bindings: [...] }]` |
| `statusBarItems` | all | `[{ id, alignment: left\|right, text?, tooltip?, command?, args?, priority?, when?, component? }]` — `text` interpolates `${context.key}` |
| `toolbarItems` | all | `[{ id, command?, args?, title?, icon?, group?, order?, when?, component? }]` — groups `navigation`, `location`, `view`, `search` |
| `sidebarSections` | all | `[{ id, title, order?, when?, component?, items?: [{ id, label, icon?, uri? \| command?, args? }] }]` |
| `sidebarItems` | all | `[{ id, title, icon?, tooltip?, when?, order?, command?, args?, resource?: "location" \| "home", uri?, children?: [same shape] }]` — rows in the sidebar's Extensions group (see below) |

Owned by `atomo.theming`: `colorThemes` (exclusive, `theming.colorTheme`;
`{ id, label, kind: light|dark|highContrast|auto, tokens?, light?, dark? }`;
`tokens` override the CSS variables of `@atomo/ui/styles.css`: `--background`,
`--foreground`, `--primary`, `--muted`, `--border`, …, `--selection`,
`--chrome`, file colors such as `--folder`), `iconThemes` (exclusive,
`theming.iconTheme`; extension/filename/folder-name → icon name, plus colors).
Owned by `atomo.palette`:
`providers` (federated, prefix-routed; `{ id, prefix, title, placeholder?, when? }`).

**Menu IDs:** `resource/context` (items; the clicked row is selected first),
`location/context` (empty area; selection cleared), `tab/context`, plus
submenus by ID (`atomo.workbench.viewAs`, `atomo.workbench.sortBy`). Groups
sort `navigation` first, then `N_name` numerically, then by name; within a
group by `order`, then title. Items are attributed to their plugin.

**Extensions in the sidebar.** `sidebarItems` rows are declarative, so sandboxed
plugins can contribute them. The sidebar groups them under **Extensions**, below
Favorites and Locations, with a tooltip naming the plugin. A click runs `command`
(with `args`) through the command service as a `pointer` gesture, so the command
receives the intent grants its `access` declares; `resource` picks what it receives:
`location` (the folder the user is in) or `home` (the home folder); without it the
command gets what any click gives it. A row without a command opens `uri`. A row
with `children` expands; the sidebar remembers which rows are open. Each row's
`when` is evaluated live (a plugin can drive it with its own `plugin.<id>.*` context
keys). A VFS provider whose plugin also lists one of its URIs here is left out of
Locations, so it does not appear twice. Plugins waiting for the user to approve
their permissions get a row here too ("Needs approval"), which opens the review.

**Slots** (default layout): `toolbar`, `sidebar.primary`, `inspector`,
`panel`, `statusbar`, plus the tab area. Users hide, move and reorder with
`workbench.slots` (`{ "<slot>": { order: [ids], hidden: [ids] } }`; IDs are
contribution or plugin IDs; a contribution ID listed in another slot's
`order` moves there).

## Context keys

Shell-owned: `window.focused`, `focus.part` (`list`, `sidebar`, `toolbar`,
`inspector`, `panel`, `palette`, `input`, `none`), `tabs.count`, `tab.kind`
(`location` or `view`), `tab.view` (the plugin tab type in front),
`pane.location` (empty while a plugin tab is in front),
`pane.location.scheme`, `pane.location.isVirtual`, `pane.location.isRoot`,
`pane.location.caps.<cap>` (from `atomo.vfs/providers` and `vfs.providers`),
`pane.viewMode`, `pane.canGoBack`, `pane.canGoForward`, `selection.count`,
`selection.kinds`, `selection.schemes`, `selection.commonMimeGroup` (MIME
top-level type, refined by `types.detect`; `mixed` when they differ),
`selection.extensions` (the selected files' extensions, lowercase, without
the dot: `'md' in selection.extensions`), `selection.allFiles`, `selection.allFolders`, `listing.loading`,
`listing.total`, `workbench.sidebarVisible`, `workbench.inspectorVisible`,
`workbench.panelVisible`. Also `config.<setting>` for every setting, the
kernel's context (`platform.os`, `platform.arch`) and `plugin.<id>.*`.

## How to extend

Every recipe is: **declare** in `atomo-plugin.json`, then **bind** at
activation. Rendering a contribution activates its plugin; nothing loads
before it is needed. Add the plugin directory with `atomo-plugin.json` and
`frontend/index.tsx`; the app embeds the manifest and the shell bundles the
code automatically. `pnpm --dir packages/shell test` validates the manifest
(`src/manifests.test.ts`).

**A command** (e.g. `atomo.ops.rename`, backend): declare it under
`contributes.commands`; implement it in Rust with `ctx.command(...)`. The
default keymap binds `atomo.ops.*` (trash, copy, cut, undo, redo) and the
`atomo.transfers.*` wrappers that add UI around them (inline rename, paste
into the current folder, new folder + rename; `atomo.transfers` also owns the
file context menus, the Transfers/Activity panel and the operation dialogs),
plus `atomo.preview.quickLook`. Resources arrive as the selection's
canonical URIs; `trustedGesture` is true for menus, keybindings, palette,
toolbar and pointer. A frontend command: `"handler": "frontend"` +
`ctx.commands.register(id, handler)`. Required `args` are prompted with a
schema form when the user runs it without them.

**A menu item:** `"atomo.workbench/menus": { "resource/context": [{ "command":
"atomo.transfers.rename", "group": "5_edit", "order": 1, "when": "selection.count ==
1 && pane.location.caps.rename" }] }`. Suggested groups: `navigation` (open),
`5_edit` (rename, duplicate), `6_copypath`, `7_favorites`,
`9_cutcopypaste`, `8_view`, `z_danger` (trash).

**An inspector section:** declare `"atomo.workbench/views": [{ "id":
"atomo.inspector.properties", "title": "Info", "slot": "inspector", "order":
10, "when": "selection.count == 1" }]`; register
`ctx.views.register("atomo.inspector.properties", Component)`. Read the
selection with `useActivePane()` + `useSelection()` + `pane.selectedRows()`
(rows) or `ctx.workbench.resolveSelection()` (URIs). `⌘I`
(`atomo.workbench.toggleInspector`) shows the region.

**A plugin tab:** see [Tabs](#tabs).

**A previewer:** contribute `"atomo.preview/previewers": [{ "id":
"acme.stl", "title": "3D Model", "selector": { "extensions": ["stl"] },
"render": "in-realm", "maxSize": 52428800 }]` (ranked; `priority:
"option"` = only offered under "Preview with…") plus a view with the same ID in
the previewer slot: `"atomo.workbench/views": [{ "id": "acme.stl", "title":
"3D Model", "slot": "atomo.preview.previewers" }]`; then
`ctx.views.register("acme.stl", ({ props }) => …)`. `props` is a
`PreviewerProps` (`uri`, capability `url` with Range support, `entry`, `mime`,
`surface`: `pane` (the inspector), `quicklook` (Space) or `tab` ("Open in
Tab")). The host (`atomo.preview`) resolves, opens and closes the capability
URL and renders the view in an attributed error boundary. Never render file
content as HTML in the shell realm: use `<img>`/media elements, text nodes, or
a `sandbox`ed iframe on the capability URL.

**Thumbnails in a view:** see `plugins/view-grid/frontend/thumbs.ts`: report
the visible entries per commit; requests (`thumbnails.request`) and cancels are
batched per frame, results arrive on `thumbnails.ready`, and each tile
subscribes to its own key.

**A location view:** `"atomo.workbench/locationViews": [{ "id": "acme.columns",
"title": "Columns", "icon": "columns", "mode": "columns" }]`;
`ctx.locationViews.register("acme.columns", ({ pane, active }) => …)`. Read
rows with `useListingVersion(pane.listing)` + `pane.listing.getRow(i)`; call
`pane.listing.ensure(start, end)` from a layout effect; select with
`pane.select({ type: "click" | "move" | "all" | … })`; activate with
`pane.activate(row, "pointer")`; menus with `pane.contextMenu({x, y}, row)`;
register a `LocationViewHandle` with `pane.registerViewHandle` (implement its
optional `editName(index, {value, selection})` for inline rename: render
`InlineEdit` from `@atomo/ui` over the name; views without it get a dialog). Mark the
scroller `data-focus-part="list"` so list keybindings apply.

**A status bar / toolbar item:** declarative (`text` with `${context.key}`, or
`command` + `icon`), or `component: true` + `ctx.views.register(id, C)`.

**A sidebar section:** declarative `items` (links to URIs or commands), or
`component: true` + `ctx.views.register(id, C)` (render a `Disclosure
variant="section"`).

**A palette provider:** contribute `"atomo.palette/providers": [{ "id":
"acme.bookmarks", "prefix": "#", "title": "Bookmarks" }]`, then
`(await ctx.services.get("atomo.palette/registry@1")).registerProvider("acme.bookmarks",
{ provide: (query, signal) => items })` (activate on `onStartupFinished`).

**A keybinding / keymap / theme:** pure JSON (`atomo.workbench/keybindings`,
`atomo.workbench/keymaps`, `atomo.theming/colorThemes` token maps).

**A service other plugins call:** `"services": { "provides": [{ "id":
"acme.x/thing@1" }] }`, then `ctx.services.provide("acme.x/thing@1", impl)`.

## UI components

`@atomo/ui` is built on shadcn/ui (Radix primitives, Tailwind CSS v4, lucide
icons); plugins use Atomo's layer: `Stack`, `Inline`, `Grid`, `ScrollView`,
`Split`, `Text`, `Heading`, `Code`, `Link`, `Badge`, `Kbd`, `Divider`,
`Button`, `IconButton`, `TextField`, `SearchField`, `Select`, `Checkbox`,
`Switch`, `Slider`, `SegmentedControl`, `Progress`, `Spinner`, `Banner`,
`EmptyState`, `Skeleton`, `Card`, `PropertyList`, `Tabs`, `Disclosure`,
`Table` (sortable columns, row selection), `DataTable`, `Toolbar`, `ListBox`, `Tree`,
`DataList`, `CodeEditor`, `Markdown`, `Treemap`, `Sunburst`, `DiffView`, `Menu`, `MenuButton`,
`ContextMenu`, `Dialog`, `Popover`, `Tooltip`, `InlineEdit`, `Form` /
`FormField` (JSON Schema), `Icon` (by name), the `Command*` parts (cmdk) and
`toast`. In-realm plugins may also style with Tailwind classes and the theme
tokens (`bg-background`, `text-muted-foreground`, `bg-selection`, …).

**Editors, documents and charts** (in-realm and, as data, in a sandbox):

- `CodeEditor { value, onChange?, changeDelay?, onSave?, language?: "markdown" | "plain",
  readOnly?, lineNumbers? (true), wrap?, revision?, onSelectionChange?, edit?, "aria-label" }` — CodeMirror 6, loaded as a
  separate chunk on first use. The editor owns the text while the user types; an incoming
  `value` is applied only when it is neither the current text nor a change the editor
  reported, so echoing `onChange` into `value` never moves the cursor (also across the
  sandbox boundary, where changes are reported after 150 ms of quiet and flushed on blur and
  ⌘S). Bump `revision` to force a replace. `onSelectionChange({ anchor, head })` reports the
  selection after the text it refers to; `edit: { id, from, to, insert, expect?, anchor?, head? }`
  asks the editor to make a change itself (once per `id`; dropped if the text between `from` and
  `to` is no longer `expect`), keeping focus and undo history: formatting buttons use it.
- `Markdown { source, onLinkClick?, compact?, maxBlocks? }` — the in-repo parser: raw HTML
  stays text, images show their alt text and are never fetched, links fire `onLinkClick(href)`
  (never for `javascript:`, `data:`, `file:` …) and never navigate. `parseMarkdown` is exported.
- `Treemap` / `Sunburst { root: ChartNode, focusId?, onFocusChange?, selectedId?, onSelect?,
  onActivate?, maxDepth?, valueFormat?: "bytes" | "number", "aria-label" }` with
  `ChartNode = { id, label, value, color?, detail?, children? }` — squarified treemap and ring
  chart in SVG; hover tooltip, click selects and drills into a node with children, the center
  (sunburst) or the top band / Backspace (treemap) goes up; tiny nodes are culled, so ~5k-node
  trees stay smooth. `pathTo(root, id)` gives the breadcrumb, `formatValue` the labels.
- `DiffView { diff, mode?: "unified" | "split", hunkActions?, onHunkAction?, lineActions?,
  onLineAction?, wrap?, emptyText?, maxLines? }` — parses `git diff` / `diff -u` output; hunk
  and line actions report a ready-to-apply `patch` (`git apply --cached [--reverse]`).
  `parseUnifiedDiff`, `hunkPatch`, `linesPatch`, `diffStats` are exported.
- `DataTable { columns: [{ id, title, align?, sortable? }], rows: [{ id, cells }], sort?,
  defaultSort?, onSortChange?, selectionMode?, selectedKeys?, onSelectionChange?, onRowAction?,
  empty? }` — the data-only `Table`, identical in a sandbox.
