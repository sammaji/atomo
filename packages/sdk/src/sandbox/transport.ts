// The MessagePort implementation of `PluginTransport`: the same `ctx`
// in-realm plugins get, backed by RPC to the host bridge plus local mirrors
// the host keeps current (settings, context keys, workbench, registry).
//
// Differences from in-realm, all because every call crosses a boundary
// asynchronously:
// - Reads (`settings.get`, `context.get`, `workbench.getState`, hooks) are
//   synchronous against the mirror and may trail the shell by one message.
// - `context.evaluate(when)` / `useWhen` answer `false` until the host has
//   evaluated a clause once; later changes are pushed.
// - Registrations are validated locally and confirmed asynchronously; a
//   host-side refusal is logged.
// - Not available (they need the shell's realm): `services`, `listings`,
//   `locationViews`, `slots`, `ui.openOverlay`, `ui.showContextMenu`,
//   `ctx.kernel`, `ctx.shell`, the pane (`workbench.activePane()` is null).
//   `prompt`'s `validate` and `withProgress` cancellation are not supported.

import type { ComponentType } from "react";
import { AtomoError, type ContextValue, type Disposable, type ViewProps, type WorkbenchState } from "../types";
import type { CommandInfo, KernelEvent, RegistrySnapshot } from "../protocol";
import type { PluginTransport } from "../plugin";
import { toDisposable } from "../plugin";
import { createAuthApi, createExecApi, createVfsApi, type SystemPort } from "../system";
import { whenKeys } from "../react";
import type { SandboxChannel } from "./channel";
import type { PushMessage, SandboxInit } from "./protocol";

type Listener<T> = (value: T) => void;

class Emitter<T> {
  private listeners = new Set<Listener<T>>();
  on(l: Listener<T>): Disposable {
    this.listeners.add(l);
    return { dispose: () => void this.listeners.delete(l) };
  }
  emit(v: T) {
    for (const l of [...this.listeners]) {
      try {
        l(v);
      } catch (e) {
        console.error("[atomo] listener failed", e);
      }
    }
  }
}

/** Contribution points whose components a sandboxed plugin may register. */
const VIEW_POINTS = ["atomo.workbench/views", "atomo.workbench/tabs", "atomo.workbench/toolbarItems", "atomo.workbench/statusBarItems", "atomo.workbench/sidebarSections"];

const unavailable = (what: string) => new AtomoError("unavailable", `${what} is not available to sandboxed plugins`);

/** Owned names (`<id>.*`), mirrors `Manifest::owns_name` for non-core plugins. */
function owns(plugin: string, key: string) {
  return key === plugin || key.startsWith(`${plugin}.`);
}

export interface PortTransport {
  transport: PluginTransport;
  /** Component registered for a view ID. */
  view(id: string): ComponentType<ViewProps> | undefined;
  /** Handler registered for a command ID. */
  command(id: string): ((args: unknown, invocation: unknown) => unknown) | undefined;
  /** Apply a push from the host. */
  push(message: PushMessage): void;
  /** Dispose everything the plugin registered. */
  disposeAll(): void;
}

export function createPortTransport(channel: SandboxChannel, init: SandboxInit): PortTransport {
  const id = init.plugin.id;
  let settings: Record<string, unknown> = { ...init.settings };
  const context = new Map<string, ContextValue>(Object.entries(init.context));
  let workbench: WorkbenchState = init.workbench;
  let registry: RegistrySnapshot = init.registry;
  const whenValues = new Map<string, boolean>();
  const watched = new Set<string>();

  const settingsChanged = new Emitter<{ key: string; value: unknown }>();
  const contextChanged = new Emitter<readonly string[]>();
  const workbenchChanged = new Emitter<WorkbenchState>();
  const registryChanged = new Emitter<RegistrySnapshot>();
  const eventListeners = new Map<number, Listener<KernelEvent>>();

  const views = new Map<string, ComponentType<ViewProps>>();
  const commands = new Map<string, (args: unknown, invocation: unknown) => unknown>();
  const ledger = new Set<Disposable>();

  const track = <T extends Disposable>(d: T): T => {
    ledger.add(d);
    const dispose = d.dispose.bind(d);
    d.dispose = () => {
      ledger.delete(d);
      dispose();
    };
    return d;
  };
  const report = (what: string) => (e: unknown) => console.error(`[${id}] ${what} refused by the host:`, e);
  const commandInfo = (cmd: string): CommandInfo | undefined => registry.commands.find((c) => c.id === cmd);
  const declaredView = (viewId: string): string | undefined => {
    for (const point of VIEW_POINTS) {
      for (const c of registry.contributions[point] ?? []) {
        if (Array.isArray(c.value) && c.value.some((v) => (v as { id?: unknown })?.id === viewId)) return c.plugin;
      }
    }
    return undefined;
  };

  const evaluate = (clause: string | undefined): boolean => {
    const src = clause?.trim();
    if (!src) return true;
    const known = whenValues.get(src);
    if (known !== undefined) return known;
    if (!watched.has(src)) {
      watched.add(src);
      channel.request("when.watch", { clause: src }).catch(report("when.watch"));
    }
    return false;
  };

  // The bridge binds the plugin's identity; streams take their event callback as a function handle.
  const system: SystemPort = {
    call: (method, params) => channel.request(method, params),
    stream: (method, params, onEvent) => channel.request(method, { ...params, onEvent }),
    cancel: (subscriptionId) => channel.request("api.cancel", { subscriptionId }),
  };

  const transport: PluginTransport = {
    plugin: init.plugin,
    env: init.env,
    strings: init.strings,
    track,
    commands: {
      register(cmd, handler, options) {
        const info = commandInfo(cmd);
        if (info) {
          if (info.plugin !== id) throw new AtomoError("forbidden", `${id} cannot register ${cmd}: declared by ${info.plugin}`);
          if (info.half !== "frontend") throw new AtomoError("invalid_params", `${cmd} is not declared with handler "frontend"`);
        } else if (!owns(id, cmd)) {
          throw new AtomoError("forbidden", `private command ${cmd} must be prefixed with ${id}.`);
        }
        if (commands.has(cmd)) throw new AtomoError("alreadyExists", `${cmd} already has a handler`);
        commands.set(cmd, handler as (args: unknown, invocation: unknown) => unknown);
        channel.request("commands.register", { id: cmd, resources: options?.resources ?? "selection" }).catch(report(`commands.register ${cmd}`));
        return track(
          toDisposable(() => {
            if (commands.get(cmd) !== handler) return;
            commands.delete(cmd);
            channel.request("commands.unregister", { id: cmd }).catch(() => {});
          }),
        );
      },
      execute: (cmd, args, options) => channel.request("commands.execute", { id: cmd, args, resources: options?.resources }),
      get: (cmd) => commandInfo(cmd),
      all: () => registry.commands,
      isEnabled: (cmd) => {
        const info = commandInfo(cmd);
        return !!info && evaluate(info.enablement);
      },
      keybindingLabel: () => null,
    },
    context: {
      get: (key) => context.get(key),
      set: (key, value) => {
        const full = key.startsWith(`plugin.${id}.`) ? key : `plugin.${id}.${key}`;
        return channel.request("context.set", { key: full, value: value ?? null });
      },
      onDidChange: (keys, listener) =>
        track(
          contextChanged.on((changed) => {
            if (!keys || changed.some((k) => keys.includes(k))) listener(changed);
          }),
        ),
      evaluate,
    },
    settings: {
      get: <T,>(key: string) => settings[key] as T | undefined,
      set: async (key, value) => {
        if (!owns(id, key)) throw new AtomoError("forbidden", `${id} may only write its own settings`);
        await channel.request("settings.set", { key, value: value === undefined ? null : value });
      },
      onDidChange: (keys, listener) =>
        track(
          settingsChanged.on(({ key, value }) => {
            if (!keys || keys.includes(key)) listener(key, value);
          }),
        ),
      all: () => settings,
    },
    events: {
      subscribe(prefixes, listener) {
        let sub: number | null = null;
        let disposed = false;
        channel
          .request<{ sub: number }>("events.subscribe", { prefixes: [...prefixes] })
          .then((r) => {
            sub = r.sub;
            if (disposed) void channel.request("events.unsubscribe", { sub }).catch(() => {});
            else eventListeners.set(sub, listener);
          })
          .catch(report("events.subscribe"));
        return track(
          toDisposable(() => {
            disposed = true;
            if (sub !== null) {
              eventListeners.delete(sub);
              void channel.request("events.unsubscribe", { sub }).catch(() => {});
            }
          }),
        );
      },
      publish: (topic, payload) => channel.request("events.publish", { topic, payload: payload ?? null }),
    },
    storage: {
      get: (key, scope) => channel.request("storage.get", { key, location: scope?.location ?? null }).then((v) => (v ?? undefined) as never),
      set: (key, value, scope) => channel.request("storage.set", { key, value: value === undefined ? null : value, location: scope?.location ?? null }),
    },
    registry: {
      snapshot: () => registry,
      onDidChange: (listener) => track(registryChanged.on(listener)),
      contributions: <T,>(point: string) => (registry.contributions[point] ?? []) as ReadonlyArray<{ plugin: string; value: T }>,
    },
    services: {
      provide: () => {
        throw unavailable("ctx.services");
      },
      get: () => Promise.reject(unavailable("ctx.services")),
      getSync: () => undefined,
    },
    views: {
      register(viewId, component) {
        const owner = declaredView(viewId);
        if (!owner) throw new AtomoError("not_found", `${viewId} is not a declared contribution`);
        if (owner !== id) throw new AtomoError("forbidden", `${id} cannot register view ${viewId}: declared by ${owner}`);
        if (views.has(viewId)) throw new AtomoError("alreadyExists", `view ${viewId} is already registered`);
        views.set(viewId, component);
        channel.request("views.register", { viewId }).catch(report(`views.register ${viewId}`));
        return track(
          toDisposable(() => {
            if (views.get(viewId) !== component) return;
            views.delete(viewId);
            channel.request("views.unregister", { viewId }).catch(() => {});
          }),
        );
      },
    },
    locationViews: {
      register: () => {
        throw unavailable("ctx.locationViews");
      },
    },
    slots: {
      items: () => [],
      onDidChange: () => ({ dispose() {} }),
      Slot: () => null,
      Item: () => null,
      TabContent: () => null,
    },
    workbench: {
      getState: () => workbench,
      onDidChange: (listener) => track(workbenchChanged.on(listener)),
      activePane: () => null,
      navigate: (uri, options) => channel.request("workbench.navigate", { uri, newTab: options?.newTab, select: options?.select }),
      openTab: (options) => {
        // The tab ID is assigned by the host; it arrives with the next workbench mirror update.
        void channel.request("workbench.openTab", options ?? {}).catch(report("workbench.openTab"));
        return undefined;
      },
      updateTab: (tabId, patch) => void channel.request("workbench.updateTab", { tabId, ...patch }).catch(report("workbench.updateTab")),
      reveal: (uri) => channel.request("workbench.reveal", { uri }),
      activateTab: (tabId) => void channel.request("workbench.activateTab", { tabId }).catch(report("workbench.activateTab")),
      closeTab: (tabId) => void channel.request("workbench.closeTab", { tabId }).catch(report("workbench.closeTab")),
      resolveSelection: () => channel.request<string[]>("workbench.resolveSelection", {}),
    },
    listings: {
      create: () => {
        throw unavailable("ctx.listings");
      },
    },
    exec: createExecApi(system),
    vfs: createVfsApi(system),
    auth: createAuthApi(system),
    ui: {
      notify: (message) => void channel.request("ui.notify", typeof message === "string" ? { message } : message).catch(report("ui.notify")),
      confirm: (options) => channel.request<boolean>("ui.confirm", options),
      prompt: (options) => channel.request<string | undefined>("ui.prompt", { ...options, validate: undefined }),
      quickPick: async (items, options) => {
        const list = await items;
        const picked = await channel.request<string | null>("ui.quickPick", { items: list.map((i) => ({ id: i.id, label: i.label, description: i.description, detail: i.detail, icon: i.icon })), ...options });
        return picked === null ? undefined : list.find((i) => i.id === picked);
      },
      showForm: (schema, options) => channel.request("ui.showForm", { schema, ...options }).then((v) => (v ?? undefined) as never),
      async withProgress(options, task) {
        const handle = await channel.request<number>("ui.progress.start", { title: options.title });
        const controller = new AbortController();
        try {
          return await task({
            signal: controller.signal,
            report: (update) => void channel.request("ui.progress.report", { handle, ...update }).catch(() => {}),
          });
        } finally {
          void channel.request("ui.progress.end", { handle }).catch(() => {});
        }
      },
      openOverlay: () => {
        throw new AtomoError("forbidden", "overlays are host chrome; use the ctx.ui dialogs");
      },
      showContextMenu: () => {
        throw new AtomoError("forbidden", "context menus are host chrome; contribute to atomo.workbench/menus");
      },
    },
    icons: {
      forEntry: (_name, kind) => ({ icon: kind === "directory" ? "folder" : "file" }),
      version: () => 0,
      onDidChange: () => ({ dispose() {} }),
    },
    kernel: {
      call: () => Promise.reject(new AtomoError("forbidden", "ctx.kernel is available to core-tier plugins only")),
      stream: () => Promise.reject(new AtomoError("forbidden", "ctx.kernel is available to core-tier plugins only")),
    },
    shell: {
      reloadPlugin: () => Promise.reject(new AtomoError("forbidden", "ctx.shell is available to core-tier plugins only")),
      frontendState: () => undefined,
      onFrontendStateChange: () => ({ dispose() {} }),
    },
  };

  return {
    transport,
    view: (viewId) => views.get(viewId),
    command: (cmd) => commands.get(cmd),
    push(m) {
      switch (m.kind) {
        case "settings": {
          settings = { ...settings };
          for (const [key, value] of m.changes) {
            if (value === null || value === undefined) delete settings[key];
            else settings[key] = value;
          }
          for (const [key, value] of m.changes) settingsChanged.emit({ key, value: value ?? undefined });
          return;
        }
        case "context": {
          const changed: string[] = [];
          for (const [key, value] of Object.entries(m.changes)) {
            if (value === null || value === undefined) context.delete(key);
            else context.set(key, value);
            changed.push(key);
          }
          if (changed.length) contextChanged.emit(changed);
          return;
        }
        case "when": {
          if (whenValues.get(m.clause) === m.value) return;
          whenValues.set(m.clause, m.value);
          contextChanged.emit(whenKeys(m.clause));
          return;
        }
        case "workbench":
          workbench = m.state;
          workbenchChanged.emit(workbench);
          return;
        case "registry":
          registry = m.snapshot;
          registryChanged.emit(registry);
          return;
        case "event":
          eventListeners.get(m.sub)?.(m.event);
          return;
      }
    },
    disposeAll() {
      for (const d of [...ledger].reverse()) {
        try {
          d.dispose();
        } catch (e) {
          console.error("[atomo] dispose failed", e);
        }
      }
      ledger.clear();
    },
  };
}
