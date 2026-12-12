// The frontend-half plugin API.
//
// Everything here is an interface: in-realm (core-tier) plugins get an
// implementation backed by direct calls into the shell; sandboxed plugins get
// one backed by a MessagePort. Plugin code only ever sees `PluginContext`, so
// the same source runs in both.

import type { ComponentType, ReactNode } from "react";
import type {
  AuthorizeResult,
  AuthStatus,
  CommandInfo,
  DiskUsageResult,
  ExecRunResult,
  InvocationSource,
  KernelEvent,
  ListingSpec,
  ReadEncoding,
  RegistrySnapshot,
  ResourceAccess,
  Row,
  Tier,
  VfsEntry,
  VfsReadResult,
} from "./protocol";
import type { SelectionState } from "./selection";

/** Every registration returns one; the host also records it and disposes leftovers on deactivation. */
export interface Disposable {
  dispose(): void;
}

/** A when-clause context value. */
export type ContextValue = boolean | number | string | readonly string[] | null | undefined;

/** Errors crossing the API carry a stable code; never parse `message`. */
export class AtomoError extends Error {
  override readonly name = "AtomoError";
  constructor(
    readonly code: string,
    message: string,
    /** Structured details from the kernel (e.g. `{ errors }` of `invalid_settings`). */
    readonly data?: unknown,
  ) {
    super(message);
  }
}

export interface PluginMeta {
  id: string;
  version: string;
  displayName: string;
  tier: Tier;
  /** Core tier and in-realm: trusted chrome, may use `ctx.kernel` and `ctx.shell`. */
  privileged: boolean;
}

export interface Env {
  /** `macos` | `windows` | `linux` | … */
  platform: string;
  /** `file://` URI of the user's home directory. */
  homeUri: string;
}

// ---------------------------------------------------------------------------
// Commands

/** What a command handler receives besides its arguments. */
export interface Invocation {
  source: InvocationSource;
  /** Menus, keybindings, palette, toolbar and pointer gestures from the shell only. */
  trustedGesture: boolean;
  /** `user`, or the ID of the plugin that executed the command. */
  caller: string;
  window: string | null;
  /** Canonical URIs in scope, usually the selection of the active tab. */
  resources: string[];
}

/** `A` is what the handler expects; arguments are not validated, so a handler checks what it relies on. */
export type CommandHandler<A = unknown> = (args: A, invocation: Invocation) => unknown;

export interface CommandRegistrationOptions {
  /**
   * `selection` (default): resolve the active selection into `invocation.resources`
   * when the caller passed none. `none`: skip it (navigation commands; cheaper).
   */
  resources?: "selection" | "none";
}

export interface ExecuteOptions {
  /**
   * The gesture that caused this call. Honoured only for privileged plugins
   * rendering trusted chrome: a list view's double-click is a `pointer`
   * gesture. Everyone else always executes as `plugin`, so a plugin can never
   * pass its own calls off as the user's.
   */
  source?: InvocationSource;
  /** Resources in scope. Omitted for a gesture: the active selection. */
  resources?: string[];
  /**
   * Let the shell show a failure to the user. Defaults to true for a gesture
   * `source`; pass false to handle errors yourself (e.g. to turn a refusal
   * into a confirmation).
   */
  reportErrors?: boolean;
}

export interface CommandsApi {
  /** Bind behaviour to a command this plugin declared with `handler: "frontend"`. */
  register<A = unknown>(id: string, handler: CommandHandler<A>, options?: CommandRegistrationOptions): Disposable;
  /** Run any command; routed to the frontend handler or the kernel. */
  execute<T = unknown>(id: string, args?: unknown, options?: ExecuteOptions): Promise<T>;
  /** Declared command, or undefined. */
  get(id: string): CommandInfo | undefined;
  /** Every declared command (registry order). */
  all(): readonly CommandInfo[];
  /** Enablement when-clause, evaluated now. Unknown commands are disabled. */
  isEnabled(id: string): boolean;
  /** Display label of the first keybinding for `id` (e.g. "⌘⇧P"), or null. */
  keybindingLabel(id: string): string | null;
}

// ---------------------------------------------------------------------------
// Context keys, settings, events, storage

export interface ContextApi {
  get(key: string): ContextValue;
  /**
   * Set a key in this plugin's namespace. `key` may be relative (`mode`) or
   * full (`plugin.<id>.mode`). `null`/`undefined` deletes it.
   */
  set(key: string, value: ContextValue): Promise<void>;
  /** `keys` null = any key. The listener gets the keys that changed. */
  onDidChange(keys: readonly string[] | null, listener: (changed: readonly string[]) => void): Disposable;
  /** Evaluate a when-clause against the current context. Invalid clauses are false. */
  evaluate(when: string | undefined): boolean;
}

export interface SettingsApi {
  get<T = unknown>(key: string): T | undefined;
  /**
   * Write one setting (own namespace; privileged plugins may write any).
   * `undefined` resets it. Unlike saving a settings page, this does not
   * reload the plugin.
   */
  set(key: string, value: unknown): Promise<void>;
  onDidChange(keys: readonly string[] | null, listener: (key: string, value: unknown) => void): Disposable;
  all(): Readonly<Record<string, unknown>>;
}

export interface EventsApi {
  /** Topic prefixes (`settings.` matches `settings.changed`). */
  subscribe(prefixes: readonly string[], listener: (event: KernelEvent) => void): Disposable;
  /** Publish on a topic in this plugin's namespace (`<id>.*`, or `<short>.*` for `atomo.<short>`). */
  publish(topic: string, payload?: unknown): Promise<void>;
}

export interface StorageScope {
  /** Per-location storage keyed by canonical URI; omitted = global. */
  location?: string;
}

export interface StorageApi {
  get<T = unknown>(key: string, scope?: StorageScope): Promise<T | undefined>;
  /** `undefined` deletes the key. */
  set(key: string, value: unknown, scope?: StorageScope): Promise<void>;
}

export interface RegistryApi {
  snapshot(): RegistrySnapshot;
  onDidChange(listener: (snapshot: RegistrySnapshot) => void): Disposable;
  /** Contributions to an extension point from usable plugins, in activation order. */
  contributions<T = unknown>(point: string): ReadonlyArray<{ plugin: string; value: T }>;
}

export interface ServicesApi {
  /** Provide a frontend service declared in this plugin's `services.provides`. */
  provide<T>(id: string, impl: T): Disposable;
  /** Get a service, activating its provider (`onService:<id>`). Rejects with `not_found`. */
  get<T>(id: string): Promise<T>;
  /** The service if its provider is already active. */
  getSync<T>(id: string): T | undefined;
}

export interface Logger {
  debug(...args: unknown[]): void;
  info(...args: unknown[]): void;
  warn(...args: unknown[]): void;
  error(...args: unknown[]): void;
}

export interface L10nApi {
  /** Resolves `%key%` (or `key`) from the plugin's bundle; `{name}` placeholders are interpolated. */
  t(key: string, args?: Record<string, string | number>): string;
}

/** Privileged (core-tier) direct access to the kernel's internal protocol. */
export interface KernelApi {
  call<T = unknown>(method: string, params?: unknown): Promise<T>;
  /** Streaming method; resolves with its result, events arrive on `onEvent`. */
  stream<T = unknown, E = unknown>(method: string, params: unknown, onEvent: (event: E) => void): Promise<T>;
}

// ---------------------------------------------------------------------------
// Views and slots

/** Props every registered view receives (slot items, tab views, previewers). */
export interface ViewProps {
  /** The contribution ID (view, tab, toolbar item, status bar item, sidebar section). */
  viewId: string;
  slot: string;
  /** Free-form props the slot owner passes down; for tab views see {@link tabViewProps}. */
  props?: Readonly<Record<string, unknown>>;
}

export interface ViewsApi {
  /**
   * Register the component for a contribution this plugin declared:
   * `atomo.workbench/views`, `atomo.workbench/tabs`, a layout, or a
   * `component: true` toolbar item, status bar item or sidebar section.
   */
  register(viewId: string, component: ComponentType<ViewProps>): Disposable;
}

/** A virtualized view onto one kernel listing: what location views draw. */
export interface ListingState {
  uri: string;
  spec: ListingSpec;
  listingId: number | null;
  status: "idle" | "loading" | "complete" | "error";
  error: string | null;
  generation: number;
  total: number;
  loaded: number;
}

/** The shell's subscription store over a kernel listing; read with `useListing`. */
export interface ListingHandle {
  subscribe(listener: () => void): () => void;
  /** Changes whenever state or any cached row changes. */
  getVersion(): number;
  getState(): ListingState;
  open(uri: string, spec?: ListingSpec): Promise<void>;
  close(): void;
  setSpec(spec: ListingSpec): Promise<void>;
  /** Type-ahead (`listing.find`, in Rust). */
  find(prefix: string, from: number): Promise<number | null>;
  /** Cached row (fresh, or a dimmed stale stand-in from the previous generation). */
  getRow(index: number): { row: Row; fresh: boolean } | undefined;
  hasRange(start: number, end: number): boolean;
  /** Fetch pages covering [start, end) that are not cached; call from a layout effect. */
  ensure(start: number, end: number): void;
  /** All rows in [start, end) for the current generation (fetches what is missing). */
  rows(start: number, end: number): Promise<Row[]>;
  /** Resolves on the next Reset. */
  nextReset(): Promise<ListingState>;
  /** Index of a row ID among cached pages, if known. */
  indexOfId(id: number): number | undefined;
}

/** What a location view exposes to the workbench (reveal, focus, rename). */
export interface LocationViewHandle {
  /** Scroll the row into view and give it keyboard focus. */
  focusIndex(index: number): void;
  focus(): void;
  /**
   * Inline rename: show a text field over the row's name, select `selection`
   * (default: all), and resolve with the text on Enter/blur, or undefined on
   * Escape. Optional: callers fall back to a dialog.
   */
  editName?(index: number, options?: { value?: string; selection?: [number, number] }): Promise<string | undefined>;
}

export type SelectAction =
  | { type: "click"; index: number; row: Row; toggle?: boolean; range?: boolean }
  | { type: "move"; index: number; extend?: boolean; toggleFocusOnly?: boolean }
  | { type: "all" }
  | { type: "none" }
  | { type: "invert" }
  | { type: "ids"; ids: readonly number[] };

/**
 * The content area while a location tab is active: its listing, selection
 * and the location view drawing it.
 */
export interface PaneApi {
  readonly listing: ListingHandle;
  /** The active location tab. */
  tab(): LocationTabState;
  /** Update selection (anchor/range/toggle semantics live in `@atomo/sdk` selection). */
  select(action: SelectAction): void;
  /** Activate a row: folders navigate, files open (`atomo.workbench.open`). */
  activate(row: Row, source: InvocationSource): void;
  /** Open `resource/context` (row under pointer, selected) or `location/context` (row null). */
  contextMenu(at: { x: number; y: number }, row: Row | null): void;
  setSpec(patch: Partial<ListingSpec>): void;
  /** Selected rows the pane knows (all of them unless "select all" spans uncached pages). */
  selectedRows(limit?: number): Row[];
  /** URI of a row in the current location, or null for non-navigable entries. */
  rowUri(row: Row): string | null;
  registerViewHandle(handle: LocationViewHandle): Disposable;
  viewHandle(): LocationViewHandle | null;
  focus(): void;
}

/** One resolved contribution in a slot, after `workbench.slots` ordering and hiding. */
export interface SlotItem {
  /** Contribution ID (view, section, toolbar item, status bar item). */
  id: string;
  /** Contributing plugin. */
  plugin: string;
  kind: "view" | "sidebarSection" | "toolbarItem" | "statusBarItem";
  title: string;
  icon?: string;
  when?: string;
  /** Rendered by a registered component (otherwise declaratively from `value`). */
  component: boolean;
  /** The raw contribution. */
  value: Readonly<Record<string, unknown>>;
}

export interface SlotProps {
  /** Slot name: `sidebar.primary`, `inspector`, `panel`, `toolbar`, `statusbar`, … */
  name: string;
  /** Passed to every contribution as `props`. */
  props?: Readonly<Record<string, unknown>>;
  /** Rendered when no contribution is visible. */
  empty?: ReactNode;
  className?: string;
}

export interface SlotsApi {
  /** Items of a slot in effective order (when-clauses are applied at render time). */
  items(slot: string): readonly SlotItem[];
  onDidChange(listener: () => void): Disposable;
  /** Renders every item of a slot, each in an attributed error boundary. */
  Slot: ComponentType<SlotProps>;
  /** Renders one item (honours its when-clause; activates its plugin on first render: `onView:<id>`). */
  Item: ComponentType<{ item: SlotItem; props?: Readonly<Record<string, unknown>> }>;
  /** Renders the active tab: the location view, or a plugin's tab view. */
  TabContent: ComponentType;
}

export interface LocationViewProps {
  pane: PaneApi;
  /** The pane is showing this view (false while a plugin tab is in front). */
  active: boolean;
}

export interface LocationViewsApi {
  /** Register the component for an `atomo.workbench/locationViews` contribution. */
  register(id: string, component: ComponentType<LocationViewProps>): Disposable;
}

// ---------------------------------------------------------------------------
// Workbench: one window, a row of tabs. A tab shows a location (through a
// location view) or a plugin's tab view.

export interface LocationTabState {
  kind: "location";
  id: string;
  uri: string;
  title: string;
  /** Location view contribution ID (e.g. `atomo.view-list`). */
  viewMode: string;
  spec: ListingSpec;
  back: readonly string[];
  forward: readonly string[];
  selection: SelectionState;
}

/** A resource a plugin tab was opened on (`openTab({ view, resource })`). */
export interface TabResource {
  uri: string;
  access: ResourceAccess;
  /**
   * The plugin may use the resource now. False until the grant arrives, and
   * for a tab restored with the session: access comes back only when the user
   * reopens it (the shell offers that on the tab when the tab type declares a
   * `command`).
   */
  granted: boolean;
}

export interface ViewTabState {
  kind: "view";
  id: string;
  /** An `atomo.workbench/tabs` contribution ID. */
  view: string;
  title: string;
  icon?: string;
  /** Plugin data, persisted with the session (keep it small and JSON-safe). */
  state?: unknown;
  resource?: TabResource;
}

export type TabState = LocationTabState | ViewTabState;

export interface WorkbenchState {
  tabs: readonly TabState[];
  activeTabId: string;
  parts: { sidebar: boolean; inspector: boolean; panel: boolean };
  /** Bumped by `atomo.workbench.focusLocation`; layouts focus their location field. */
  locationFocusRequest: number;
}

export interface NavigateOptions {
  newTab?: boolean;
  /** Replace the current history entry instead of pushing. */
  replace?: boolean;
  /** Select this entry name after the listing loads (reveal). */
  select?: string;
}

export interface OpenLocationTabOptions {
  /** Defaults to the current location (or home). */
  uri?: string;
  /** Open without switching to it. */
  background?: boolean;
}

export interface OpenViewTabOptions {
  /** The `atomo.workbench/tabs` contribution to show. */
  view: string;
  /** Defaults to the contribution's title. */
  title?: string;
  icon?: string;
  state?: unknown;
  background?: boolean;
  /**
   * Keep access to a resource for as long as the tab is open. Honoured only
   * while a command of this plugin that the user ran is still executing, and
   * only for a URI that invocation received in `resources` (with no more
   * access than the command declared). Other requests are refused.
   */
  resource?: { uri: string; access: ResourceAccess };
}

export type OpenTabOptions = OpenLocationTabOptions | OpenViewTabOptions;

/** What a plugin may change on its own tab. */
export interface TabPatch {
  title?: string;
  icon?: string;
  state?: unknown;
}

export function isViewTabOptions(options: OpenTabOptions | undefined): options is OpenViewTabOptions {
  return !!options && typeof (options as OpenViewTabOptions).view === "string";
}

export interface WorkbenchApi {
  getState(): WorkbenchState;
  onDidChange(listener: (state: WorkbenchState) => void): Disposable;
  /** The content area when a location tab is active; null while a plugin tab is in front. */
  activePane(): PaneApi | null;
  navigate(uri: string, options?: NavigateOptions): Promise<void>;
  /** Open a location tab or a plugin tab; returns the new tab's ID. */
  openTab(options?: OpenTabOptions): string | undefined;
  /** Retitle a plugin tab or replace its state (only the tab view's own plugin may). */
  updateTab(tabId: string, patch: TabPatch): void;
  /** Navigate to the parent of `uri` and select it. */
  reveal(uri: string): Promise<void>;
  activateTab(tabId: string): void;
  closeTab(tabId: string): void;
  /** Canonical URIs of the selection in the active location tab, fetched if needed. */
  resolveSelection(): Promise<string[]>;
}

/**
 * The workbench model as the shell drives it (the `atomo.workbench/model@1`
 * service): plugins get `WorkbenchApi`, the shell also records the resource
 * grants of plugin tabs.
 */
export interface WorkbenchService extends WorkbenchApi {
  setTabResource(tabId: string, resource: TabResource): void;
}

/** What a tab view finds in `ViewProps.props`. */
export interface TabViewData {
  tabId: string;
  state: unknown;
  /** The tab is the one in front. */
  active: boolean;
  /** The resource the tab was opened on, if any. */
  resource?: TabResource;
}

function tabResourceOf(v: unknown): TabResource | undefined {
  if (!v || typeof v !== "object") return undefined;
  const r = v as Record<string, unknown>;
  if (typeof r.uri !== "string" || (r.access !== "read" && r.access !== "write")) return undefined;
  return { uri: r.uri, access: r.access, granted: r.granted === true };
}

/** The tab data of a view rendered as a tab, or null for other slots. */
export function tabViewProps(view: ViewProps): TabViewData | null {
  const p = view.props;
  if (view.slot !== "tab" || !p || typeof p.tabId !== "string") return null;
  const resource = tabResourceOf(p.resource);
  return { tabId: p.tabId, state: p.state, active: p.active === true, ...(resource ? { resource } : {}) };
}

// ---------------------------------------------------------------------------
// Files, programs and accounts: broker-checked kernel APIs. A sandboxed
// plugin may use what its grants allow (consented permissions, plus what the
// user handed it by running its commands); first-party plugins act for the
// shell.

export interface ExecOptions {
  /** Working directory: a `file:` URI the plugin may read. */
  cwd?: string;
  /** Written to the program's standard input (closed otherwise). */
  stdin?: string;
  /** Default 30 s, at most 10 min; the program is killed after it. */
  timeoutMs?: number;
  /** Aborting kills the program; the call rejects with `cancelled`. */
  signal?: AbortSignal;
}

export type ExecResult = ExecRunResult;

export interface ExecApi {
  /**
   * Run a program the plugin's `exec` permission names, without a shell:
   * `args` are passed verbatim and the environment is minimal. Resolves
   * whatever the exit code; check `code`.
   */
  run(program: string, args?: readonly string[], options?: ExecOptions): Promise<ExecResult>;
}

export interface VfsReadOptions {
  /** `base64` (default): one chunk at `offset`; `utf8`: the whole file as text. */
  encoding?: ReadEncoding;
  offset?: number;
  /** Bytes (base64 only; default 64 KiB, at most 1 MiB). */
  length?: number;
}

export interface VfsTextFile {
  text: string;
  /** Pass to `write` as `expectVersion` to save only if nobody changed the file. */
  version: string;
  size: number;
}

export interface VfsWriteOptions {
  /** Fail with `conflict` unless the file still has this version. */
  expectVersion?: string;
}

export interface VfsListOptions {
  /** From a previous page's `next`. */
  cursor?: number;
  /** Entries per page (default 1000, at most 5000). */
  limit?: number;
}

export interface VfsListPage {
  /** Sorted by name. */
  entries: VfsEntry[];
  next?: number;
  done: boolean;
}

export interface DiskUsageProgress {
  scanned: number;
  bytes: number;
}

export interface DiskUsageOptions {
  /** Levels reported as nodes (default 6). */
  maxDepth?: number;
  /** Children smaller than this fraction of their parent are grouped as `(other)` (default 0.002). */
  minFraction?: number;
  signal?: AbortSignal;
  onProgress?(progress: DiskUsageProgress): void;
}

export interface VfsApi {
  stat(uri: string): Promise<VfsEntry>;
  /** One page of a folder's entries. */
  list(uri: string, options?: VfsListOptions): Promise<VfsListPage>;
  /** Every entry of a folder (pages through `list`). */
  listAll(uri: string): Promise<VfsEntry[]>;
  read(uri: string, options?: VfsReadOptions): Promise<VfsReadResult>;
  /** The whole file as UTF-8 text (at most 8 MiB; `invalidEncoding` otherwise). */
  readText(uri: string): Promise<VfsTextFile>;
  /** Create or atomically replace a file (at most 16 MiB). */
  write(uri: string, content: string | Uint8Array, options?: VfsWriteOptions): Promise<VfsEntry>;
  /** What takes up the space under `uri`, as a tree. */
  diskUsage(uri: string, options?: DiskUsageOptions): Promise<DiskUsageResult>;
}

export interface AuthApi {
  /**
   * Sign in with a provider this plugin declares in `atomo.auth/providers`
   * (OAuth in the system browser). Only from a command the user runs.
   */
  authorize(provider: string): Promise<AuthorizeResult>;
  status(provider: string): Promise<AuthStatus>;
  signOut(provider: string): Promise<void>;
}

// ---------------------------------------------------------------------------
// UI: host-rendered, trusted chrome

export type NotifyKind = "info" | "success" | "warning" | "error";

export interface NotifyOptions {
  message: string;
  detail?: string;
  kind?: NotifyKind;
  /** ms; 0 keeps it until dismissed. Default 5000 (errors 8000). */
  timeoutMs?: number;
  actions?: ReadonlyArray<{ label: string; run(): void }>;
}

export interface ConfirmOptions {
  title: string;
  message?: string;
  confirmLabel?: string;
  cancelLabel?: string;
  destructive?: boolean;
}

export interface PromptOptions {
  title: string;
  message?: string;
  value?: string;
  placeholder?: string;
  /** Return an error message to block submission. */
  validate?(value: string): string | null | undefined;
  /** Select this range of the initial value (e.g. the name without its extension). */
  selection?: [number, number];
}

export interface QuickPickItem {
  id: string;
  label: string;
  description?: string;
  detail?: string;
  icon?: string;
}

export interface QuickPickOptions {
  title?: string;
  placeholder?: string;
}

export interface FormOptions<T> {
  title: string;
  description?: string;
  value?: Partial<T>;
  submitLabel?: string;
}

export interface ProgressReporter {
  report(update: { message?: string; fraction?: number }): void;
  readonly signal: AbortSignal;
}

export interface OverlayOptions {
  /** Dims the app and traps focus (default true). */
  modal?: boolean;
  size?: "small" | "medium" | "large" | "full";
  /** Accessible label of the overlay. */
  label?: string;
  /** Top-anchored like a palette instead of centered. */
  placement?: "center" | "top";
}

export interface OverlayHandle extends Disposable {
  close(): void;
}

export interface OverlayProps {
  close(): void;
}

export interface UiApi {
  notify(message: string | NotifyOptions): void;
  confirm(options: ConfirmOptions): Promise<boolean>;
  prompt(options: PromptOptions): Promise<string | undefined>;
  quickPick<T extends QuickPickItem>(items: readonly T[] | Promise<readonly T[]>, options?: QuickPickOptions): Promise<T | undefined>;
  /** Render a JSON Schema form; resolves with the value or undefined when cancelled. */
  showForm<T = Record<string, unknown>>(schema: unknown, options: FormOptions<T>): Promise<T | undefined>;
  withProgress<T>(options: { title: string; cancellable?: boolean }, task: (progress: ProgressReporter) => Promise<T>): Promise<T>;
  /** Mount a component in the host's overlay layer (palette, dialogs). */
  openOverlay<P extends object>(component: ComponentType<P & OverlayProps>, props: P, options?: OverlayOptions): OverlayHandle;
  /** Open a contributed menu (`resource/context`, `location/context`, `tab/context`, …) at a point. */
  showContextMenu(menuId: string, at: { x: number; y: number }, options?: { resources?: string[]; args?: unknown }): void;
}

// ---------------------------------------------------------------------------
// File icons (resolved from the active icon theme)

export interface FileIconSpec {
  /** An `@atomo/ui` icon name (`folder`, `image`, `code`, …). */
  icon: string;
  /** A design token for its color, e.g. `--color-image`. */
  color?: string;
}

export interface IconsApi {
  /** Never runs plugin code per row: a lookup in the compiled icon theme. */
  forEntry(name: string, kind: Row["kind"]): FileIconSpec;
  /** Bumped when the icon theme changes. */
  version(): number;
  onDidChange(listener: () => void): Disposable;
}

// ---------------------------------------------------------------------------
// The context

export interface ShellApi {
  /** Restart a plugin's frontend half (after a failure, or to apply changes). */
  reloadPlugin(id: string): Promise<void>;
  /** Frontend-half state of a plugin as the host sees it. */
  frontendState(id: string): { state: string; error: string | null } | undefined;
  onFrontendStateChange(listener: () => void): Disposable;
}

export interface PluginContext {
  readonly plugin: PluginMeta;
  readonly env: Env;
  readonly commands: CommandsApi;
  readonly context: ContextApi;
  readonly settings: SettingsApi;
  readonly events: EventsApi;
  readonly storage: StorageApi;
  readonly registry: RegistryApi;
  readonly services: ServicesApi;
  readonly views: ViewsApi;
  readonly locationViews: LocationViewsApi;
  readonly slots: SlotsApi;
  readonly workbench: WorkbenchApi;
  readonly listings: { create(): ListingHandle };
  readonly exec: ExecApi;
  readonly vfs: VfsApi;
  readonly auth: AuthApi;
  readonly ui: UiApi;
  readonly icons: IconsApi;
  readonly kernel: KernelApi;
  readonly shell: ShellApi;
  readonly log: Logger;
  readonly l10n: L10nApi;
  /** Track any disposable; disposed on deactivation (like VS Code's `context.subscriptions`). */
  track<T extends Disposable>(disposable: T): T;
}

export interface PluginModule {
  activate(ctx: PluginContext): void | Promise<void>;
  deactivate?(): void | Promise<void>;
}
