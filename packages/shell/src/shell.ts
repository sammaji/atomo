// The shell's composition root: one instance per window. It owns the
// mirrors of kernel state, the context-key store, the command, keybinding,
// menu and slot services, the overlay manager and the plugin host, and builds
// each plugin's `ctx`. Everything users see is contributed by plugins; the
// shell only wires them together.

import type { ComponentType } from "react";
import {
  AtomoError,
  createAuthApi,
  createExecApi,
  createPluginContext,
  createVfsApi,
  isViewTabOptions,
  type CommandHandler,
  type Bootstrap,
  type Disposable,
  type Env,
  type Hello,
  type KernelEvent,
  type ListingHandle,
  type LocationViewProps,
  type PluginContext,
  type PluginInfo,
  type RegistrySnapshot,
  type SystemPort,
  type ViewProps,
  type WorkbenchApi,
} from "@atomo/sdk";
import { CommandService } from "./core/commands";
import { ContextKeyService, configKeys, type WhenEngineLike } from "./core/context";
import { EventHub } from "./core/events";
import { IconService } from "./core/icons";
import { InvocationTracker } from "./core/invocations";
import { errorText, toAtomoError, type KernelPort } from "./core/kernelPort";
import { KeybindingService, platformOf, type Platform } from "./core/keybindings";
import { MenuService } from "./core/menus";
import { OverlayStore } from "./core/overlays";
import { RegistryStore } from "./core/registry";
import { ServiceRegistry } from "./core/services";
import { SettingsStore } from "./core/settings";
import { ShellKeys } from "./core/shellKeys";
import { SlotService } from "./core/slots";
import { TabResourceService } from "./core/tabResources";
import { ComponentRegistry } from "./core/views";
import { WorkbenchProxy } from "./core/workbenchProxy";
import { PluginHost, type ModuleLoader } from "./host/pluginHost";
import type { SandboxHost } from "./sandbox/host";
import { createUiApi } from "./host/uiApi";
import { forgetActivation, slotComponents } from "./host/render";

export interface ShellInit {
  hello: Hello;
  bootstrap: Bootstrap;
  kernel: KernelPort;
  engine: WhenEngineLike | null;
  loaders: ReadonlyMap<string, ModuleLoader>;
  createListing(): ListingHandle;
  window?: string;
  /**
   * The sandbox runtime for third-party frontend halves. DOM-dependent, so
   * injected, and loaded on first use: it is not part of the boot bundle.
   */
  loadSandboxHost?(shell: Shell): Promise<SandboxHost>;
}

const isRecord = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

/** `atomo.<short>` may use `<short>.*`; everyone may use `<id>.*` (mirrors `Manifest::owns_name`). */
export function ownsName(plugin: string, key: string): boolean {
  const has = (prefix: string) => key === prefix || key.startsWith(`${prefix}.`);
  return has(plugin) || (plugin.startsWith("atomo.") && has(plugin.slice("atomo.".length)));
}

export class Shell {
  readonly env: Env;
  readonly platform: Platform;
  readonly kernel: KernelPort;
  readonly registry: RegistryStore;
  readonly settings: SettingsStore;
  readonly context: ContextKeyService;
  readonly events: EventHub;
  readonly services: ServiceRegistry;
  readonly commands: CommandService;
  readonly keybindings: KeybindingService;
  readonly menus: MenuService;
  readonly slots: SlotService;
  readonly overlays = new OverlayStore();
  readonly views = new ComponentRegistry<ViewProps>("view");
  readonly locationViews = new ComponentRegistry<LocationViewProps>("location view");
  readonly workbench: WorkbenchProxy;
  readonly icons: IconService;
  readonly host: PluginHost;
  readonly shellKeys: ShellKeys;
  readonly invocations = new InvocationTracker();
  readonly tabResources: TabResourceService;
  private sandboxHost: SandboxHost | null = null;
  private sandboxHostLoading: Promise<SandboxHost> | null = null;
  private readonly init: ShellInit;
  private readonly windowId: string;
  /** The registry refresh in flight, if any: a reload waits for it. */
  private refreshing: Promise<void> | null = null;
  /** Plugins already reloaded for `registry.changed {reloaded}`. */
  private readonly devReloads = new Set<string>();

  constructor(init: ShellInit) {
    this.init = init;
    this.windowId = init.window ?? "main";
    this.kernel = init.kernel;
    this.env = { platform: init.hello.platform, homeUri: init.hello.homeUri };
    this.platform = platformOf(init.hello.platform);
    this.registry = new RegistryStore(init.bootstrap.registry);
    this.settings = new SettingsStore(init.bootstrap.settings, (key, value) => this.kernel.call("settings.set", { key, value }));
    this.context = new ContextKeyService(init.engine);
    this.context.patch({ ...init.bootstrap.context, ...configKeys(init.bootstrap.settings) });
    this.events = new EventHub(this.kernel);
    this.host = new PluginHost({
      registry: this.registry,
      loaders: init.loaders,
      createContext: (info, track) => this.createContext(info, track),
      report: (id, state, error) => void this.kernel.call("plugins.reportFrontendState", { id, state, error }).catch(() => {}),
      sandbox: init.loadSandboxHost
        ? {
            activate: async (info, track) => (await this.loadSandboxes()!).activate(info, track),
            deactivate: async (id) => this.sandboxHost?.deactivate(id),
            abort: (id) => this.sandboxHost?.abort(id),
          }
        : undefined,
    });
    this.services = new ServiceRegistry(this.registry, (plugin, reason) => this.host.activate(plugin, reason));
    this.workbench = new WorkbenchProxy(this.services);
    this.icons = new IconService(this.services);
    this.commands = new CommandService({
      registry: this.registry,
      context: this.context,
      kernel: this.kernel,
      window: this.windowId,
      activateFor: (id, plugin) => this.host.activate(plugin, `onCommand:${id}`),
      selection: () => this.workbench.resolveSelection(),
      location: () => {
        const tab = this.workbench.activeTab();
        return tab?.kind === "location" ? tab.uri : null;
      },
      invocations: this.invocations,
      promptArgs: (info, schema, partial) =>
        createUiApi(this.uiDeps(), null).showForm<Record<string, unknown>>(schema, { title: info.title, value: partial, submitLabel: "Run" }),
      onError: (id, err, source) => {
        if (source === "plugin" || err.code === "cancelled") return;
        const title = this.registry.command(id)?.title ?? id;
        createUiApi(this.uiDeps(), null).notify({ kind: "error", message: `${title} failed`, detail: err.message });
      },
    });
    this.keybindings = new KeybindingService(this.platform, this.context, (command, args) => {
      void this.commands.execute(command, args, { source: "keybinding", reportErrors: true }).catch(() => {});
    });
    this.menus = new MenuService(this.registry, this.context, (c) => this.keybindings.label(c));
    this.slots = new SlotService(this.registry, this.settings);
    this.shellKeys = new ShellKeys(this.context, this.workbench, this.registry, this.kernel);
    this.tabResources = new TabResourceService({
      kernel: this.kernel,
      invocations: this.invocations,
      workbench: () => this.workbench.service(),
      onWorkbenchChange: (listener) => this.workbench.onDidChange(listener),
    });
  }

  /** The sandbox host once loaded (null before first use, or in a shell without sandboxes). */
  get sandboxes(): SandboxHost | null {
    return this.sandboxHost;
  }

  /** Load the sandbox host (once); null if this shell runs no sandboxed halves. */
  loadSandboxes(): Promise<SandboxHost> | null {
    if (!this.init.loadSandboxHost) return null;
    this.sandboxHostLoading ??= this.init.loadSandboxHost(this).then((h) => (this.sandboxHost = h));
    return this.sandboxHostLoading;
  }

  uiDeps() {
    return { overlays: this.overlays, menus: this.menus, commands: this.commands };
  }

  /** Wire kernel events, keys and keybindings. Call once, before activating plugins. */
  start(): void {
    this.keybindings.rebuild(this.registry, this.settings);
    this.settings.onDidChange(null, (key, value) => {
      this.context.set(`config.${key}`, value);
      if (key === "workbench.keymap" || key === "workbench.keybindings") this.keybindings.rebuild(this.registry, this.settings);
    });
    this.registry.onDidChange(() => {
      this.keybindings.rebuild(this.registry, this.settings);
      void this.host.reconcile();
    });
    this.events.subscribe(["settings.changed", "context.changed", "registry.changed", "plugin.reloaded"], (e) => this.onKernelEvent(e));
    // A plugin that stops takes its dialogs and toasts with it.
    this.host.onDidChange((id) => {
      const state = this.host.state(id).state;
      if (state === "inactive" || state === "failed") this.overlays.closeAllFor(id);
    });
    this.shellKeys.start();
    if (typeof window !== "undefined") {
      window.addEventListener("keydown", (e) => {
        if (this.keybindings.dispatch(e)) {
          e.preventDefault();
          e.stopPropagation();
        }
      });
    }
  }

  private onKernelEvent(e: KernelEvent) {
    const p = isRecord(e.payload) ? e.payload : {};
    switch (e.topic) {
      case "settings.changed":
        if (typeof p.key === "string") this.settings.apply(p.key, p.value);
        return;
      case "context.changed":
        if (typeof p.key === "string") this.context.set(p.key, p.value);
        return;
      case "registry.changed": {
        const refreshing = this.refreshRegistry();
        this.refreshing = refreshing;
        // Dev hot reload. Kernels that also send `plugin.reloaded {reason: "dev"}` are deduplicated below.
        if (typeof p.reloaded === "string") {
          const id = p.reloaded;
          this.devReloads.add(id);
          void refreshing.then(() => this.reloadPlugin(id));
        }
        return;
      }
      case "plugin.reloaded": {
        if (typeof p.id !== "string") return;
        const id = p.id;
        if (p.reason === "dev" && this.devReloads.delete(id)) return;
        void (this.refreshing ?? Promise.resolve()).then(() => this.reloadPlugin(id));
        return;
      }
    }
  }

  /**
   * Restart a plugin's frontend half: the kernel reloaded it (settings were
   * saved, or its files changed in dev mode). A running half is torn down
   * (ledger disposed, sandbox recreated) and activated again, and its views
   * re-render; a half that never ran stays lazy.
   */
  async reloadPlugin(id: string): Promise<void> {
    this.sandboxHost?.invalidate(id);
    forgetActivation(this, id);
    try {
      if (await this.host.reload(id)) console.info(`[atomo] reloaded ${id}`);
    } catch (e) {
      console.error(`[atomo] reloading ${id} failed`, e);
    }
  }

  async refreshRegistry(): Promise<void> {
    try {
      const [snapshot, settings] = await Promise.all([
        this.kernel.call<RegistrySnapshot>("registry.snapshot", {}),
        this.kernel.call<Record<string, unknown>>("settings.getAll", {}),
      ]);
      this.settings.replaceAll(settings);
      this.registry.replace(snapshot);
    } catch (e) {
      console.error("[atomo] registry refresh failed", e);
    }
  }

  isPrivileged(info: PluginInfo): boolean {
    return info.tier === "core" && info.frontend === "in-realm";
  }

  /** Build a plugin's `ctx` over the in-realm transport (direct calls). */
  createContext(info: PluginInfo, track: <T extends Disposable>(d: T) => T): PluginContext {
    const id = info.id;
    const privileged = this.isPrivileged(info);
    const declaredBy = (point: string, contributionId: string): string | undefined =>
      this.registry.items<{ id?: string }>(point).find((c) => c.value?.id === contributionId)?.plugin;
    const ui = createUiApi(this.uiDeps(), id);
    const requirePrivilege = (what: string) => {
      if (!privileged) throw new AtomoError("forbidden", `${what} is available to core-tier plugins only`);
    };
    const components = slotComponents(this);
    const system = this.systemPort();

    return createPluginContext({
      plugin: { id, version: info.version, displayName: info.displayName || id, tier: info.tier, privileged },
      env: this.env,
      track,
      commands: {
        register: (cmd, handler, options) => track(this.commands.register(id, cmd, handler as CommandHandler, options)),
        execute: (cmd, args, options) => {
          // Trusted chrome executing a user's gesture acts as the user; everything else as the plugin.
          const asUser = privileged && !!options?.source && options.source !== "plugin";
          return this.commands.execute(cmd, args, {
            source: asUser ? options!.source! : "plugin",
            resources: options?.resources,
            callerPlugin: asUser ? null : id,
            reportErrors: asUser && options?.reportErrors !== false,
          });
        },
        get: (cmd) => this.registry.command(cmd),
        all: () => this.registry.snapshot.commands,
        isEnabled: (cmd) => this.commands.isEnabled(cmd),
        keybindingLabel: (cmd) => this.keybindings.label(cmd),
      },
      context: {
        get: (key) => this.context.get(key),
        set: (key, value) => {
          const full = key.startsWith(`plugin.${id}.`) ? key : `plugin.${id}.${key}`;
          return this.kernel.call("context.set", { plugin: id, key: full, value: value ?? null });
        },
        onDidChange: (keys, listener) => track(this.context.onDidChange(keys, listener)),
        evaluate: (when) => this.context.evaluate(when),
      },
      settings: {
        get: (key) => this.settings.get(key),
        set: async (key, value) => {
          if (!privileged && !ownsName(id, key)) throw new AtomoError("forbidden", `${id} may only write its own settings`);
          await this.settings.set(key, value);
        },
        onDidChange: (keys, listener) => track(this.settings.onDidChange(keys, listener)),
        all: () => this.settings.all(),
      },
      events: {
        subscribe: (prefixes, listener) => track(this.events.subscribe(prefixes, listener)),
        publish: (topic, payload) => this.events.publish(id, topic, payload),
      },
      storage: {
        get: (key, scope) => this.kernel.call("storage.get", { plugin: id, scope: scope?.location ? `location:${scope.location}` : "", key }).then((v) => (v ?? undefined) as never),
        set: (key, value, scope) =>
          this.kernel.call("storage.set", { plugin: id, scope: scope?.location ? `location:${scope.location}` : "", key, value: value === undefined ? null : value }),
      },
      registry: {
        snapshot: () => this.registry.snapshot,
        onDidChange: (listener) => track(this.registry.onDidChange(listener)),
        contributions: (point) => this.registry.contributions(point),
      },
      services: {
        provide: (sid, impl) => track(this.services.provide(id, sid, impl)),
        get: (sid) => this.services.get(sid),
        getSync: (sid) => this.services.getSync(sid),
      },
      views: {
        register: (viewId, component) => {
          const owner =
            declaredBy("atomo.workbench/views", viewId) ??
            declaredBy("atomo.workbench/tabs", viewId) ??
            declaredBy("atomo.workbench/layouts", viewId) ??
            declaredBy("atomo.workbench/toolbarItems", viewId) ??
            declaredBy("atomo.workbench/statusBarItems", viewId) ??
            declaredBy("atomo.workbench/sidebarSections", viewId);
          if (!owner) throw new AtomoError("not_found", `${viewId} is not a declared contribution`);
          return track(this.views.register(id, viewId, component as ComponentType<ViewProps>, owner));
        },
      },
      locationViews: {
        register: (viewId, component) => {
          const owner = declaredBy("atomo.workbench/locationViews", viewId);
          if (!owner) throw new AtomoError("not_found", `${viewId} is not a declared location view`);
          return track(this.locationViews.register(id, viewId, component, owner));
        },
      },
      slots: {
        items: (slot) => this.slots.items(slot),
        onDidChange: (listener) => track(this.slots.onDidChange(listener)),
        ...components,
      },
      workbench: this.workbenchFor(id, privileged),
      listings: { create: () => this.init.createListing() },
      exec: createExecApi(system, id),
      vfs: createVfsApi(system),
      auth: createAuthApi(system, id),
      ui: {
        ...ui,
        openOverlay: (component, props, options) => track(ui.openOverlay(component, props, options)),
      },
      icons: this.icons,
      kernel: {
        call: <T,>(method: string, params?: unknown) => {
          requirePrivilege("ctx.kernel");
          return this.kernel.call<T>(method, params ?? {}).catch((e: unknown): never => {
            throw toAtomoError(e);
          });
        },
        stream: (method, params, onEvent) => {
          requirePrivilege("ctx.kernel");
          return this.kernel.stream(method, params, onEvent);
        },
      },
      shell: {
        reloadPlugin: async (pid) => {
          requirePrivilege("ctx.shell");
          this.sandboxHost?.invalidate(pid);
          forgetActivation(this, pid);
          if (!(await this.host.reload(pid))) await this.host.activate(pid, "reload");
        },
        frontendState: (pid) => {
          const s = this.host.state(pid);
          return s.state === "inactive" && !this.host.hasModule(pid) ? undefined : s;
        },
        onFrontendStateChange: (listener) => track(this.host.onDidChange(() => listener())),
      },
    });
  }

  /** Kernel API calls of an in-realm half: as the shell, which names the plugin where the method takes one. */
  systemPort(): SystemPort {
    return {
      call: <T,>(method: string, params: Record<string, unknown>) => this.kernel.call<T>(method, params).catch((e: unknown): never => {
        throw toAtomoError(e);
      }),
      stream: <T, E>(method: string, params: Record<string, unknown>, onEvent: (event: E) => void) => this.kernel.stream<T, E>(method, params, onEvent).catch((e: unknown): never => {
        throw toAtomoError(e);
      }),
      cancel: async (subscriptionId) => {
        await this.kernel.call("events.unsubscribe", { subscriptionId });
      },
    };
  }

  /**
   * `ctx.workbench` of one plugin: the shared model, except that only the
   * plugin that declared a tab view may retitle its tabs or replace their
   * state, and a tab opened on a resource goes through the tab-resource
   * service.
   */
  workbenchFor(plugin: string, privileged: boolean): WorkbenchApi {
    const proxy = this.workbench;
    return {
      getState: () => proxy.getState(),
      onDidChange: (listener) => proxy.onDidChange(listener),
      activePane: () => proxy.activePane(),
      navigate: (uri, options) => proxy.navigate(uri, options),
      openTab: (options) => {
        if (!isViewTabOptions(options) || !options.resource) return proxy.openTab(options);
        const owner = this.registry.items<{ id?: string }>("atomo.workbench/tabs").find((c) => c.value?.id === options.view)?.plugin;
        if (owner !== plugin) throw new AtomoError("forbidden", `${plugin} can open resources only in its own tabs`);
        return this.tabResources.open(plugin, { ...options, resource: options.resource });
      },
      updateTab: (tabId, patch) => {
        const tab = proxy.getState().tabs.find((t) => t.id === tabId);
        if (!tab || tab.kind !== "view") throw new AtomoError("not_found", `no plugin tab ${tabId}`);
        const owner = this.registry.items<{ id?: string }>("atomo.workbench/tabs").find((c) => c.value?.id === tab.view)?.plugin;
        if (!privileged && owner !== plugin) throw new AtomoError("forbidden", `${plugin} cannot update a tab of ${owner ?? "another plugin"}`);
        proxy.updateTab(tabId, { title: patch.title, icon: patch.icon, ...("state" in patch ? { state: patch.state } : {}) });
      },
      reveal: (uri) => proxy.reveal(uri),
      activateTab: (tabId) => proxy.activateTab(tabId),
      closeTab: (tabId) => proxy.closeTab(tabId),
      resolveSelection: () => proxy.resolveSelection(),
    };
  }

  /** Report an error from shell code to the user. */
  notifyError(message: string, e: unknown): void {
    createUiApi(this.uiDeps(), null).notify({ kind: "error", message, detail: errorText(e) });
  }
}
