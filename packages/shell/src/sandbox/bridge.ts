// The host bridge of one sandboxed plugin half: the only thing
// a sandbox can ask the shell for. The bridge is created with the plugin's
// identity bound in; requests never name a plugin, and only the operations
// in `OPS` exist. Kernel calls go out through a port bound with `asPlugin`,
// so the kernel binds the same identity and refuses internal methods.
//
// Allowlist (everything else is `forbidden`):
//   commands.register/unregister/execute   settings.set (own namespace)
//   context.set (own namespace, kernel-checked)   events.subscribe/unsubscribe/publish
//   storage.get/set   views.register/unregister   when.watch
//   ui.notify/confirm/prompt/quickPick/showForm/progress.*   (host-rendered, attributed)
//   workbench.navigate/openTab/updateTab (own tabs)/activateTab/closeTab/reveal/resolveSelection
//   exec.run   vfs.stat/list/read/write/diskUsage   auth.authorize/status/signOut   api.cancel
// File, program and account calls are relayed to the kernel through the
// plugin-bound port: the broker checks each against the plugin's grants. The
// bridge only shapes their parameters. It also tells the broker about user
// intent, as trusted chrome: a gesture-run command of a non-core plugin is
// bracketed by `broker.beginInvocation` / `endInvocation` (its declared
// `access` is minted for the invocation's resources, and the bracket stays
// open until the handler has settled), a tab opened on a resource during
// that invocation keeps it (`broker.openResource`), and a view declaring
// `selection:read` reports the visible selection with `broker.viewSelection`.
//
// It also keeps the sandbox's mirrors current: the settings it may read (own
// plus PUBLIC_SETTINGS), context keys (minus `config.*` of hidden settings),
// the workbench model and the registry.

import type { ComponentType } from "react";
import {
  AtomoError,
  type Disposable,
  type Invocation,
  type InvocationSource,
  type KernelEvent,
  type NotifyKind,
  type OpenViewTabOptions,
  type PluginInfo,
  type ProgressReporter,
  type QuickPickItem,
  type UiApi,
  type ViewProps,
  type WorkbenchApi,
  type WorkbenchState,
} from "@atomo/sdk";
import type { PushMessage } from "@atomo/sdk/sandbox-protocol";
import type { CommandService } from "../core/commands";
import type { ContextKeyService } from "../core/context";
import type { KernelPort } from "../core/kernelPort";
import type { RegistryStore } from "../core/registry";
import type { SettingsStore } from "../core/settings";
import type { ComponentRegistry } from "../core/views";

/** Settings of the platform any plugin may read, besides its own. */
export const PUBLIC_SETTINGS: ReadonlySet<string> = new Set([
  "theming.colorTheme",
  "theming.iconTheme",
  "workbench.showHidden",
  "workbench.directoriesFirst",
  "workbench.defaultViewMode",
  "view-grid.tileSize",
]);

/** Contribution points a sandboxed plugin may bind components to (not layouts: the root is trusted chrome). */
const VIEW_POINTS = ["atomo.workbench/views", "atomo.workbench/tabs", "atomo.workbench/toolbarItems", "atomo.workbench/statusBarItems", "atomo.workbench/sidebarSections"];

const MAX_WATCHED_CLAUSES = 256;
const MAX_SUBSCRIPTIONS = 64;

export interface BridgeDeps {
  plugin: PluginInfo;
  /** The kernel bound to this plugin (`asPlugin`). */
  kernel: KernelPort;
  /** The shell's own kernel port: broker notifications about user intent. */
  shellKernel: KernelPort;
  registry: RegistryStore;
  settings: SettingsStore;
  context: ContextKeyService;
  commands: CommandService;
  views: ComponentRegistry<ViewProps>;
  workbench: WorkbenchApi;
  /** `ctx.ui` attributed to this plugin. */
  ui: UiApi;
  /** Record a registration in the plugin's ledger. */
  track<T extends Disposable>(d: T): T;
  /** The host component that renders `viewId` from the sandbox. */
  remoteView(viewId: string): ComponentType<ViewProps>;
  /** Run a command handler inside the sandbox. */
  invokeCommand(id: string, args: unknown, invocation: unknown): Promise<unknown>;
  /** Send a mirror update or event to the sandbox. */
  push(message: PushMessage): void;
  /** Schedule a coalesced push (per animation frame). */
  schedule?(fn: () => void): void;
  /** Open one of the plugin's tabs on a resource (checked against its live invocations). */
  openResourceTab?(options: OpenViewTabOptions & { resource: NonNullable<OpenViewTabOptions["resource"]> }): string | undefined;
  /** Resolves when work the plugin's running invocations hold has settled. */
  invocationsSettled?(): Promise<void>;
}

type Params = Record<string, unknown>;
type Op = (p: Params) => unknown;

function obj(v: unknown): Params {
  if (v === undefined || v === null) return {};
  if (typeof v !== "object" || Array.isArray(v)) throw new AtomoError("invalid_params", "params must be an object");
  return v as Params;
}

function str(p: Params, key: string, max = 4096): string {
  const v = p[key];
  if (typeof v !== "string" || v.length === 0 || v.length > max) throw new AtomoError("invalid_params", `\`${key}\` must be a non-empty string`);
  return v;
}

function optStr(p: Params, key: string, max = 4096): string | undefined {
  const v = p[key];
  if (v === undefined || v === null) return undefined;
  if (typeof v !== "string" || v.length > max) throw new AtomoError("invalid_params", `\`${key}\` must be a string`);
  return v;
}

function optBool(p: Params, key: string): boolean | undefined {
  const v = p[key];
  return typeof v === "boolean" ? v : undefined;
}

function optNum(p: Params, key: string, min: number, max: number): number | undefined {
  const v = p[key];
  if (v === undefined || v === null) return undefined;
  if (typeof v !== "number" || !Number.isFinite(v)) throw new AtomoError("invalid_params", `\`${key}\` must be a number`);
  return Math.min(max, Math.max(min, v));
}

/** Copy the defined values: kernel params never carry a key the sandbox invented. */
function defined(values: Record<string, unknown>): Params {
  return Object.fromEntries(Object.entries(values).filter(([, v]) => v !== undefined));
}

function strings(v: unknown, key: string, max: number): string[] {
  if (!Array.isArray(v) || v.length > max || !v.every((s) => typeof s === "string" && s.length <= 4096)) {
    throw new AtomoError("invalid_params", `\`${key}\` must be an array of strings`);
  }
  return v as string[];
}

/** Largest `vfs.write` / `exec.run` stdin payload accepted from a sandbox (the kernel caps again). */
const MAX_PAYLOAD = 24 * 1024 * 1024;

/** Plugin tab state from a sandbox: plain JSON data of bounded size. */
const MAX_TAB_STATE = 64 * 1024;

function tabState(v: unknown): unknown {
  if (v === undefined || v === null) return undefined;
  let json: string | undefined;
  try {
    json = JSON.stringify(v);
  } catch {
    throw new AtomoError("invalid_params", "tab state must be JSON data");
  }
  if (json === undefined) return undefined;
  if (json.length > MAX_TAB_STATE) throw new AtomoError("limitExceeded", "tab state is too large");
  return JSON.parse(json) as unknown;
}

/** `<id>` or `<id>.*`: a third-party plugin's namespace. */
export function ownsKey(plugin: string, key: string): boolean {
  return key === plugin || key.startsWith(`${plugin}.`);
}

export class SandboxBridge {
  readonly id: string;
  private readonly disposables: Disposable[] = [];
  private readonly commandRegs = new Map<string, Disposable>();
  private readonly viewRegs = new Map<string, Disposable>();
  private readonly subscriptions = new Map<number, Disposable>();
  private readonly watched = new Map<string, Disposable>();
  private readonly progress = new Map<number, { reporter: ProgressReporter | null; done(): void }>();
  private nextSub = 1;
  private nextProgress = 1;
  private disposed = false;
  private readonly ops: Record<string, Op>;

  constructor(private readonly deps: BridgeDeps) {
    this.id = deps.plugin.id;
    this.ops = this.buildOps();
  }

  /** Names of every operation a sandbox may request. */
  static readonly OPS: readonly string[] = [
    "commands.register",
    "commands.unregister",
    "commands.execute",
    "settings.set",
    "context.set",
    "events.subscribe",
    "events.unsubscribe",
    "events.publish",
    "storage.get",
    "storage.set",
    "views.register",
    "views.unregister",
    "when.watch",
    "ui.notify",
    "ui.confirm",
    "ui.prompt",
    "ui.quickPick",
    "ui.showForm",
    "ui.progress.start",
    "ui.progress.report",
    "ui.progress.end",
    "workbench.navigate",
    "workbench.openTab",
    "workbench.updateTab",
    "workbench.activateTab",
    "workbench.closeTab",
    "workbench.reveal",
    "workbench.resolveSelection",
    "exec.run",
    "vfs.stat",
    "vfs.list",
    "vfs.read",
    "vfs.write",
    "vfs.diskUsage",
    "auth.authorize",
    "auth.status",
    "auth.signOut",
    "api.cancel",
  ];

  /** Handle one request from the sandbox. Unknown operations are refused. */
  async handle(op: unknown, params: unknown): Promise<unknown> {
    if (this.disposed) throw new AtomoError("unavailable", "the sandbox was stopped");
    if (typeof op !== "string" || !Object.prototype.hasOwnProperty.call(this.ops, op)) {
      throw new AtomoError("forbidden", `${this.id}: \`${String(op)}\` is not part of the sandbox API`);
    }
    return this.ops[op]!(obj(params));
  }

  // -------------------------------------------------------------------------
  // Mirrors

  /** What this plugin may read of the settings. */
  visibleSetting(key: string): boolean {
    return ownsKey(this.id, key) || PUBLIC_SETTINGS.has(key);
  }

  visibleSettings(all: Readonly<Record<string, unknown>> = this.deps.settings.all()): Record<string, unknown> {
    return Object.fromEntries(Object.entries(all).filter(([k]) => this.visibleSetting(k)));
  }

  visibleContextKey(key: string): boolean {
    return !key.startsWith("config.") || this.visibleSetting(key.slice("config.".length));
  }

  visibleContext(): Record<string, import("@atomo/sdk").ContextValue> {
    return Object.fromEntries(Object.entries(this.deps.context.snapshot()).filter(([k]) => this.visibleContextKey(k)));
  }

  /** The workbench as data (selections included; the pane handle is not). */
  workbenchState(): WorkbenchState {
    return this.deps.workbench.getState();
  }

  /** Start pushing mirror updates. */
  start(): void {
    const schedule = this.deps.schedule ?? ((fn: () => void) => queueMicrotask(fn));
    let workbenchQueued = false;
    let contextQueue: Record<string, unknown> | null = null;
    this.disposables.push(
      this.deps.settings.onDidChange(null, (key, value) => {
        if (this.visibleSetting(key)) this.deps.push({ t: "push", kind: "settings", changes: [[key, value ?? null]] });
      }),
      this.deps.context.onDidChange(null, (changed) => {
        const keys = changed.filter((k) => this.visibleContextKey(k));
        if (!keys.length) return;
        const flush = contextQueue === null;
        contextQueue ??= {};
        for (const k of keys) contextQueue[k] = this.deps.context.get(k) ?? null;
        if (flush) {
          schedule(() => {
            const changes = contextQueue ?? {};
            contextQueue = null;
            if (!this.disposed) this.deps.push({ t: "push", kind: "context", changes: changes as Record<string, null> });
          });
        }
      }),
      this.deps.workbench.onDidChange(() => {
        if (workbenchQueued) return;
        workbenchQueued = true;
        schedule(() => {
          workbenchQueued = false;
          if (!this.disposed) this.deps.push({ t: "push", kind: "workbench", state: this.workbenchState() });
        });
      }),
      this.deps.registry.onDidChange((snapshot) => this.deps.push({ t: "push", kind: "registry", snapshot })),
    );
  }

  /** Tear down everything the sandbox created through the bridge. */
  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    const all = [...this.disposables, ...this.subscriptions.values(), ...this.watched.values(), ...this.commandRegs.values(), ...this.viewRegs.values()];
    for (const d of all.reverse()) {
      try {
        d.dispose();
      } catch (e) {
        console.error("[atomo] bridge dispose failed", e);
      }
    }
    for (const p of this.progress.values()) p.done();
    this.progress.clear();
    this.subscriptions.clear();
    this.watched.clear();
    this.commandRegs.clear();
    this.viewRegs.clear();
  }

  // -------------------------------------------------------------------------
  // Operations

  private tabOwner(view: string): string | undefined {
    return this.deps.registry.items<{ id?: string }>("atomo.workbench/tabs").find((c) => c.value?.id === view)?.plugin;
  }

  private declaredViewOwner(viewId: string): string | undefined {
    for (const point of VIEW_POINTS) {
      const found = this.deps.registry.items<{ id?: string }>(point).find((c) => c.value?.id === viewId);
      if (found) return found.plugin;
    }
    return undefined;
  }

  /** Mint the command's declared `access` for a user's gesture; null if the broker grants nothing. */
  private async beginInvocation(command: string, invocation: Invocation): Promise<string | null> {
    try {
      const r = await this.deps.shellKernel.call<{ invocationId?: string } | null>("broker.beginInvocation", {
        command,
        source: invocation.source,
        resources: invocation.resources,
      });
      return r?.invocationId ?? null;
    } catch (e) {
      console.warn(`[atomo] ${this.id}: no intent grants for ${command}`, e);
      return null;
    }
  }

  private declaresSelectionRead(viewId: string): boolean {
    return VIEW_POINTS.some((point) =>
      this.deps.registry
        .items<{ id?: string; access?: unknown }>(point)
        .some((c) => c.plugin === this.id && c.value?.id === viewId && Array.isArray(c.value.access) && c.value.access.includes("selection:read")),
    );
  }

  /** Keep the broker told which resources a `selection:read` view shows (debounced). */
  private reportViewSelection(viewId: string): Disposable {
    let timer: ReturnType<typeof setTimeout> | null = null;
    let last = "";
    const report = () => {
      timer = null;
      void this.deps.workbench.resolveSelection().then((resources) => {
        const key = resources.join("\n");
        if (key === last || this.disposed) return;
        last = key;
        return this.deps.shellKernel.call("broker.viewSelection", { plugin: this.id, viewId, resources });
      }).catch((e) => console.warn(`[atomo] ${this.id}: view selection not reported`, e));
    };
    const sub = this.deps.workbench.onDidChange(() => {
      if (timer === null) timer = setTimeout(report, 100);
    });
    report();
    return {
      dispose: () => {
        sub.dispose();
        if (timer !== null) clearTimeout(timer);
        void this.deps.shellKernel.call("broker.viewSelection", { plugin: this.id, viewId, resources: [] }).catch(() => {});
      },
    };
  }

  private buildOps(): Record<string, Op> {
    const d = this.deps;
    const id = this.id;
    const name = d.plugin.displayName || id;
    const attributed = (message: string) => (d.plugin.tier === "core" ? message : `${name}: ${message}`);
    return {
      "commands.register": (p) => {
        const cmd = str(p, "id", 256);
        if (this.commandRegs.has(cmd)) throw new AtomoError("alreadyExists", `${cmd} already has a handler`);
        const resources = p.resources === "none" ? "none" : "selection";
        const run = async (args: unknown, invocation: Invocation) => {
          const lease = invocation.trustedGesture && d.plugin.tier !== "core" ? await this.beginInvocation(cmd, invocation) : null;
          try {
            return await d.invokeCommand(cmd, args, invocation);
          } finally {
            // Grants the handler started using (a tab's resource) need the invocation open until they land.
            if (lease) {
              await d.invocationsSettled?.().catch(() => {});
              void d.shellKernel.call("broker.endInvocation", { invocationId: lease }).catch(() => {});
            }
          }
        };
        const reg = d.track(d.commands.register(id, cmd, run, { resources }));
        this.commandRegs.set(cmd, reg);
        return null;
      },
      "commands.unregister": (p) => {
        const cmd = str(p, "id", 256);
        this.commandRegs.get(cmd)?.dispose();
        this.commandRegs.delete(cmd);
        return null;
      },
      "commands.execute": (p) => {
        const cmd = str(p, "id", 256);
        const resources = p.resources === undefined || p.resources === null ? undefined : strings(p.resources, "resources", 10_000);
        // Always as the plugin: never a trusted gesture.
        return d.commands.execute(cmd, p.args ?? undefined, { source: "plugin" as InvocationSource, callerPlugin: id, resources, kernel: d.kernel });
      },
      "settings.set": async (p) => {
        const key = str(p, "key", 256);
        if (!ownsKey(id, key)) throw new AtomoError("forbidden", `${id} may only write its own settings`);
        await d.settings.set(key, p.value ?? undefined);
        return null;
      },
      "context.set": (p) => d.kernel.call("context.set", { key: str(p, "key", 256), value: p.value ?? null }),
      "events.subscribe": async (p) => {
        const prefixes = strings(p.prefixes, "prefixes", 32);
        if (prefixes.length === 0 || prefixes.some((s) => s.length === 0)) throw new AtomoError("invalid_params", "subscribe to explicit topic prefixes");
        if (this.subscriptions.size >= MAX_SUBSCRIPTIONS) throw new AtomoError("limitExceeded", "too many event subscriptions");
        const sub = this.nextSub++;
        let kernelId: number | null = null;
        let closed = false;
        const disposable: Disposable = {
          dispose: () => {
            closed = true;
            if (kernelId !== null) void d.kernel.call("events.unsubscribe", { subscriptionId: kernelId }).catch(() => {});
          },
        };
        this.subscriptions.set(sub, disposable);
        const r = await d.kernel.stream<{ subscriptionId: number }, { type: string; event?: KernelEvent }>("events.subscribe", { topics: prefixes }, (m) => {
          if (!closed && m.type === "event" && m.event) d.push({ t: "push", kind: "event", sub, event: m.event });
        });
        kernelId = r.subscriptionId;
        if (closed) void d.kernel.call("events.unsubscribe", { subscriptionId: kernelId }).catch(() => {});
        // The kernel's subscription ID never reaches the sandbox: it can only close its own.
        return { sub };
      },
      "events.unsubscribe": (p) => {
        const sub = Number(p.sub);
        this.subscriptions.get(sub)?.dispose();
        this.subscriptions.delete(sub);
        return null;
      },
      "events.publish": (p) => d.kernel.call("events.publish", { topic: str(p, "topic", 256), payload: p.payload ?? null }),
      "storage.get": (p) => {
        const location = optStr(p, "location");
        return d.kernel.call("storage.get", { scope: location ? `location:${location}` : "", key: str(p, "key", 512) });
      },
      "storage.set": (p) => {
        const location = optStr(p, "location");
        return d.kernel.call("storage.set", { scope: location ? `location:${location}` : "", key: str(p, "key", 512), value: p.value ?? null });
      },
      "views.register": (p) => {
        const viewId = str(p, "viewId", 256);
        const owner = this.declaredViewOwner(viewId);
        if (!owner) throw new AtomoError("not_found", `${viewId} is not a declared contribution`);
        const reg = d.track(d.views.register(id, viewId, d.remoteView(viewId), owner));
        const selection = this.declaresSelectionRead(viewId) ? this.reportViewSelection(viewId) : null;
        this.viewRegs.set(viewId, selection ? { dispose: () => (selection.dispose(), reg.dispose()) } : reg);
        return null;
      },
      "views.unregister": (p) => {
        const viewId = str(p, "viewId", 256);
        this.viewRegs.get(viewId)?.dispose();
        this.viewRegs.delete(viewId);
        return null;
      },
      "when.watch": (p) => {
        const clause = str(p, "clause", 2048);
        if (this.watched.has(clause)) return null;
        if (this.watched.size >= MAX_WATCHED_CLAUSES) throw new AtomoError("limitExceeded", "too many watched when-clauses");
        // Only keys the plugin may read: a clause over hidden settings is evaluated without them.
        const compiled = d.context.compile(clause);
        if (compiled.keys.some((k) => !this.visibleContextKey(k))) throw new AtomoError("forbidden", `${clause} reads settings ${id} cannot see`);
        const w = d.context.watch(clause, (value) => d.push({ t: "push", kind: "when", clause, value }));
        this.watched.set(clause, w);
        d.push({ t: "push", kind: "when", clause, value: w.value() });
        return null;
      },
      "ui.notify": (p) => {
        const kind = (["info", "success", "warning", "error"] as const).find((k) => k === p.kind) as NotifyKind | undefined;
        const actions = Array.isArray(p.actions)
          ? p.actions
              .slice(0, 3)
              .filter((a): a is { label: string; run: () => void } => !!a && typeof a.label === "string" && typeof a.run === "function")
              .map((a) => ({ label: a.label.slice(0, 64), run: () => void Promise.resolve(a.run()).catch(() => {}) }))
          : undefined;
        const timeout = typeof p.timeoutMs === "number" ? Math.max(0, Math.min(60_000, p.timeoutMs)) : undefined;
        d.ui.notify({ message: attributed(str(p, "message", 1000)), detail: optStr(p, "detail", 4000), kind, timeoutMs: timeout === 0 ? 60_000 : timeout, actions });
        return null;
      },
      "ui.confirm": (p) =>
        d.ui.confirm({
          title: attributed(str(p, "title", 200)),
          message: optStr(p, "message", 4000),
          confirmLabel: optStr(p, "confirmLabel", 64),
          cancelLabel: optStr(p, "cancelLabel", 64),
          destructive: optBool(p, "destructive"),
        }),
      "ui.prompt": async (p) => {
        const selection = Array.isArray(p.selection) && p.selection.length === 2 && p.selection.every((n) => typeof n === "number") ? (p.selection as [number, number]) : undefined;
        const v = await d.ui.prompt({ title: attributed(str(p, "title", 200)), message: optStr(p, "message", 4000), value: optStr(p, "value"), placeholder: optStr(p, "placeholder", 200), selection });
        return v ?? null;
      },
      "ui.quickPick": async (p) => {
        if (!Array.isArray(p.items) || p.items.length > 10_000) throw new AtomoError("invalid_params", "`items` must be an array");
        const items: QuickPickItem[] = [];
        for (const raw of p.items) {
          const i = obj(raw);
          if (typeof i.id !== "string" || typeof i.label !== "string") continue;
          items.push({ id: i.id, label: i.label.slice(0, 500), description: optStr(i, "description", 500), detail: optStr(i, "detail", 1000) });
        }
        const picked = await d.ui.quickPick(items, { title: optStr(p, "title", 200) && attributed(optStr(p, "title", 200)!), placeholder: optStr(p, "placeholder", 200) });
        return picked?.id ?? null;
      },
      "ui.showForm": async (p) => {
        if (!p.schema || typeof p.schema !== "object") throw new AtomoError("invalid_params", "`schema` must be a JSON Schema object");
        const v = await d.ui.showForm(p.schema, {
          title: attributed(str(p, "title", 200)),
          description: optStr(p, "description", 4000),
          value: p.value && typeof p.value === "object" ? (p.value as Record<string, unknown>) : undefined,
          submitLabel: optStr(p, "submitLabel", 64),
        });
        return v ?? null;
      },
      "ui.progress.start": (p) => {
        const handle = this.nextProgress++;
        let done!: () => void;
        const finished = new Promise<void>((resolve) => (done = resolve));
        const entry: { reporter: ProgressReporter | null; done(): void } = { reporter: null, done: () => done() };
        this.progress.set(handle, entry);
        void d.ui.withProgress({ title: attributed(str(p, "title", 200)) }, (reporter) => {
          entry.reporter = reporter;
          return finished;
        });
        return handle;
      },
      "ui.progress.report": (p) => {
        const entry = this.progress.get(Number(p.handle));
        const fraction = typeof p.fraction === "number" && Number.isFinite(p.fraction) ? Math.max(0, Math.min(1, p.fraction)) : undefined;
        entry?.reporter?.report({ message: optStr(p, "message", 1000), fraction });
        return null;
      },
      "ui.progress.end": (p) => {
        const handle = Number(p.handle);
        this.progress.get(handle)?.done();
        this.progress.delete(handle);
        return null;
      },
      "workbench.navigate": async (p) => {
        await d.workbench.navigate(str(p, "uri"), { newTab: optBool(p, "newTab"), select: optStr(p, "select", 1024) });
        return null;
      },
      "workbench.openTab": (p) => {
        const view = optStr(p, "view", 256);
        const background = optBool(p, "background");
        if (view === undefined) return d.workbench.openTab({ uri: optStr(p, "uri"), background }) ?? null;
        if (this.tabOwner(view) !== id) throw new AtomoError("forbidden", `${id} can only open its own tab types`);
        const options = { view, title: optStr(p, "title", 200), icon: optStr(p, "icon", 64), state: tabState(p.state), background };
        if (p.resource === undefined || p.resource === null) return d.workbench.openTab(options) ?? null;
        const r = obj(p.resource);
        const access = r.access === "write" ? "write" : r.access === "read" ? "read" : null;
        if (!access) throw new AtomoError("invalid_params", "`resource.access` must be \"read\" or \"write\"");
        if (!d.openResourceTab) throw new AtomoError("unavailable", "tabs cannot hold resources in this shell");
        return d.openResourceTab({ ...options, resource: { uri: str(r, "uri"), access } }) ?? null;
      },
      "workbench.updateTab": (p) => {
        const tabId = str(p, "tabId", 64);
        const tab = d.workbench.getState().tabs.find((t) => t.id === tabId);
        if (!tab || tab.kind !== "view") throw new AtomoError("not_found", `no plugin tab ${tabId}`);
        if (this.tabOwner(tab.view) !== id) throw new AtomoError("forbidden", `${id} can only update its own tabs`);
        d.workbench.updateTab(tabId, { title: optStr(p, "title", 200), icon: optStr(p, "icon", 64), ...("state" in p ? { state: tabState(p.state) } : {}) });
        return null;
      },
      "workbench.activateTab": (p) => {
        d.workbench.activateTab(str(p, "tabId", 64));
        return null;
      },
      "workbench.closeTab": (p) => {
        const tabId = str(p, "tabId", 64);
        const tab = d.workbench.getState().tabs.find((t) => t.id === tabId);
        if (tab?.kind !== "view" || this.tabOwner(tab.view) !== id) throw new AtomoError("forbidden", `${id} can only close its own tabs`);
        d.workbench.closeTab(tabId);
        return null;
      },
      "workbench.reveal": async (p) => {
        await d.workbench.reveal(str(p, "uri"));
        return null;
      },
      "workbench.resolveSelection": () => d.workbench.resolveSelection(),
      ...this.systemOps(),
    };
  }

  /** Kernel API relays: parameters are rebuilt from known keys, identity comes from the port. */
  private systemOps(): Record<string, Op> {
    const d = this.deps;
    const stream = (method: string, p: Params, params: Params) => {
      const onEvent = typeof p.onEvent === "function" ? (p.onEvent as (e: unknown) => unknown) : null;
      return d.kernel.stream(method, params, (event) => {
        if (onEvent) void Promise.resolve(onEvent(event)).catch(() => {});
      });
    };
    return {
      "exec.run": (p) => {
        const stdin = optStr(p, "stdin", MAX_PAYLOAD);
        return stream("exec.run", p, defined({ program: str(p, "program", 4096), args: p.args === undefined ? [] : strings(p.args, "args", 4096), cwd: optStr(p, "cwd"), stdin, timeoutMs: optNum(p, "timeoutMs", 1, 600_000) }));
      },
      "vfs.stat": (p) => d.kernel.call("vfs.stat", { uri: str(p, "uri") }),
      "vfs.list": (p) => d.kernel.call("vfs.list", defined({ uri: str(p, "uri"), cursor: optNum(p, "cursor", 0, Number.MAX_SAFE_INTEGER), limit: optNum(p, "limit", 1, 5000) })),
      "vfs.read": (p) => {
        const encoding = p.encoding === undefined ? undefined : p.encoding === "utf8" || p.encoding === "base64" ? p.encoding : null;
        if (encoding === null) throw new AtomoError("invalid_params", "`encoding` must be \"utf8\" or \"base64\"");
        return d.kernel.call("vfs.read", defined({ uri: str(p, "uri"), offset: optNum(p, "offset", 0, Number.MAX_SAFE_INTEGER), length: optNum(p, "length", 1, 1 << 20), encoding }));
      },
      "vfs.write": (p) =>
        d.kernel.call("vfs.write", defined({ uri: str(p, "uri"), text: optStr(p, "text", MAX_PAYLOAD), base64: optStr(p, "base64", MAX_PAYLOAD), expectVersion: optStr(p, "expectVersion", 64) })),
      "vfs.diskUsage": (p) => stream("vfs.diskUsage", p, defined({ uri: str(p, "uri"), maxDepth: optNum(p, "maxDepth", 0, 32), minFraction: optNum(p, "minFraction", 0, 1) })),
      "auth.authorize": (p) => d.kernel.call("auth.authorize", { provider: str(p, "provider", 256) }),
      "auth.status": (p) => d.kernel.call("auth.status", { provider: str(p, "provider", 256) }),
      "auth.signOut": async (p) => {
        await d.kernel.call("auth.signOut", { provider: str(p, "provider", 256) });
        return null;
      },
      // The kernel lets a plugin cancel only its own streams.
      "api.cancel": async (p) => {
        await d.kernel.call("events.unsubscribe", { subscriptionId: optNum(p, "subscriptionId", 0, Number.MAX_SAFE_INTEGER) ?? -1 });
        return null;
      },
    };
  }
}
