// The sandbox host: one isolated sandbox per sandboxed plugin
// half per window, created lazily on activation from a warm spare (so the
// first sandboxed view shows quickly), killed by a heartbeat watchdog when it stops
// responding. The in-realm `PluginHost` delegates `frontend.runtime ==
// "sandbox"` plugins here; their contributions bind to host components that
// render the plugin's Remote DOM tree.
//
// Code delivery: the shell fetches the plugin's single-file bundle from its
// own `atomo-plugin` origin and hands it to the sandbox over the control port;
// the sandbox itself has no network (`connect-src 'none'`).

import type { ComponentType } from "react";
import { AtomoError, type Disposable, type Env, type OpenViewTabOptions, type PluginInfo, type UiApi, type ViewProps, type WorkbenchApi } from "@atomo/sdk";
import { SANDBOX_PROTOCOL, encodeValue, type SandboxInit } from "@atomo/sdk/sandbox-protocol";
import type { CommandService } from "../core/commands";
import type { ContextKeyService } from "../core/context";
import { Emitter } from "../core/emitter";
import type { KernelPort } from "../core/kernelPort";
import type { RegistryStore } from "../core/registry";
import type { SettingsStore } from "../core/settings";
import type { ComponentRegistry } from "../core/views";
import { SandboxBridge } from "./bridge";
import { SpawnError, type SandboxContainer, type SandboxMode } from "./containers";
import { Sandbox, type WatchdogOptions } from "./sandbox";
import { SPARE_LABEL, pluginUrl, protocolUrl } from "./urls";

/**
 * The package-relative path of a sandboxed half's bundle: the manifest's
 * `frontend.module`, `frontend/index.js` by default. The `atomo-plugin`
 * protocol serves only `frontend/<plain segments>`.
 */
export function bundlePath(info: Pick<PluginInfo, "id" | "frontendModule">): string {
  const module = (info.frontendModule ?? "frontend/index.js").replace(/^\.\//, "");
  const segments = module.split("/");
  if (segments[0] !== "frontend" || segments.length < 2 || segments.some((s) => !/^[A-Za-z0-9_-][A-Za-z0-9._-]*$/.test(s))) {
    throw new AtomoError("invalidPlugin", `${info.id}: frontend.module "${module}" must be a file under frontend/ (plain names only); the sandbox can only load code served from there`);
  }
  return module;
}

export interface ContainerFactory {
  /** A sandbox frame at `url`, bootstrapped and ready to load. */
  frame(url: string): Promise<SandboxContainer>;
  /** The fallback container (a shell-created worker with tamed globals). */
  worker(): SandboxContainer;
}

export interface SandboxHostDeps {
  registry: RegistryStore;
  settings: SettingsStore;
  context: ContextKeyService;
  commands: CommandService;
  views: ComponentRegistry<ViewProps>;
  workbench: WorkbenchApi;
  kernel: KernelPort;
  env: Env;
  /** `ctx.ui` attributed to a plugin (host-rendered, trusted chrome). */
  ui(plugin: string): UiApi;
  /** The component that renders a sandboxed view on the host. */
  remoteView(host: SandboxHost, plugin: string, viewId: string): ComponentType<ViewProps>;
  /** A sandbox died (watchdog, crash): the plugin host marks the half failed. */
  onCrash(plugin: string, reason: string): void;
  containers: ContainerFactory;
  windows: boolean;
  /** Override bundle loading (tests). Default: fetch the plugin's `frontendModule` (`frontend/index.js`) from its origin. */
  fetchCode?(plugin: PluginInfo): Promise<string>;
  watchdog?: WatchdogOptions;
  /** Coalescing scheduler for mirror pushes. */
  schedule?(fn: () => void): void;
  /** Open a plugin's tab on a resource (the shell's tab-resource service). */
  openResourceTab?(plugin: string, options: OpenViewTabOptions & { resource: NonNullable<OpenViewTabOptions["resource"]> }): string | undefined;
  /** Resolves when work held by the plugin's running invocations has settled. */
  invocationsSettled?(plugin: string): Promise<void>;
}

export interface ActivationTiming {
  plugin: string;
  /** Whether a warm spare frame was used. */
  warm: boolean;
  mode: SandboxMode;
  totalMs: number;
  fetchMs: number;
  containerMs: number;
  startMs: number;
  activateMs: number;
}

export class SandboxHost {
  private sandboxes = new Map<string, Sandbox>();
  private spare: Promise<SandboxContainer | null> | null = null;
  private codeCache = new Map<string, string>();
  /** Per-plugin reload counter: busts every cache between the bundle and the sandbox. */
  private generations = new Map<string, number>();
  private changed = new Emitter<string>();
  private deaths = new Map<string, string>();
  /** The path in use: `frame` (iframe + worker) or `worker` (fallback); null until known. */
  mode: SandboxMode | null = null;
  /** Why the frame path is not used, if it is not. */
  fallbackReason: string | null = null;
  readonly timings: ActivationTiming[] = [];

  constructor(private readonly deps: SandboxHostDeps) {
    deps.registry.onDidChange(() => this.codeCache.clear());
  }

  sandbox(plugin: string): Sandbox | undefined {
    return this.sandboxes.get(plugin);
  }

  /** Why the plugin's last sandbox died, if it crashed. */
  deathReason(plugin: string): string | undefined {
    return this.deaths.get(plugin);
  }

  onDidChange(listener: (plugin: string) => void): Disposable {
    return this.changed.on(listener);
  }

  /** Keep one spare frame ready (no-op on the fallback path). */
  warm(): void {
    if (this.mode === "worker" || this.spare) return;
    const spare = this.deps.containers
      .frame(protocolUrl(SPARE_LABEL, "__sandbox", this.deps.windows))
      .then((c) => this.checkEngine(c))
      .catch((e) => {
        console.warn("[atomo] could not prepare a sandbox frame", e);
        if (this.spare === spare) this.spare = null;
        return null;
      });
    this.spare = spare;
  }

  /** Resolves when the spare frame is ready (false on the fallback path or failure). */
  async spareReady(): Promise<boolean> {
    return !!(await this.spare);
  }

  /** An engine that can't start workers in opaque-origin frames gets the fallback. */
  private checkEngine(c: SandboxContainer): SandboxContainer | null {
    if (c.workers && !c.workers.ok) {
      this.mode = "worker";
      this.fallbackReason = `workers are unavailable in opaque-origin frames: ${c.workers.error ?? "unknown"}`;
      console.warn(`[atomo] sandbox: ${this.fallbackReason}; using shell-created workers with tamed globals`);
      c.terminate();
      return null;
    }
    return c;
  }

  private async takeContainer(info: PluginInfo): Promise<{ container: SandboxContainer; warm: boolean }> {
    if (this.mode !== "worker") {
      const spare = this.spare;
      this.spare = null;
      const warmed = spare ? await spare : null;
      if (warmed) return { container: warmed, warm: true };
      // Awaiting the spare may have revealed that this engine needs the fallback.
      if ((this.mode as SandboxMode | null) !== "worker") {
        const fresh = this.checkEngine(await this.deps.containers.frame(pluginUrl(info.id, "__sandbox", this.deps.windows)));
        if (fresh) return { container: fresh, warm: false };
      }
    }
    return { container: this.deps.containers.worker(), warm: false };
  }

  /** A dev reload rebuilt the plugin's bundle: never serve the old code again. */
  invalidate(id: string): void {
    this.generations.set(id, (this.generations.get(id) ?? 0) + 1);
    for (const key of this.codeCache.keys()) if (key.startsWith(`${id}@`)) this.codeCache.delete(key);
  }

  private async code(info: PluginInfo): Promise<string> {
    const generation = this.generations.get(info.id) ?? 0;
    const key = `${info.id}@${info.version}#${generation}`;
    const cached = this.codeCache.get(key);
    if (cached !== undefined) return cached;
    let code: string;
    if (this.deps.fetchCode) code = await this.deps.fetchCode(info);
    else {
      const module = bundlePath(info);
      // The query only defeats caches (the protocol ignores it); responses are `no-store` anyway.
      const url = pluginUrl(info.id, module, this.deps.windows) + (generation ? `?v=${generation}` : "");
      const res = await fetch(url, { cache: "no-store" });
      if (!res.ok) throw new AtomoError("not_found", `${info.id}: ${module} (${res.status}); build the plugin's sandbox bundle`);
      code = await res.text();
    }
    this.codeCache.set(key, code);
    return code;
  }

  /** Start the plugin's sandbox and run its `activate`. Registrations go into `track` (the plugin's ledger). */
  async activate(info: PluginInfo, track: <T extends Disposable>(d: T) => T): Promise<void> {
    const id = info.id;
    if (this.sandboxes.get(id)?.alive) throw new AtomoError("alreadyExists", `${id} already has a sandbox`);
    this.deaths.delete(id);
    const t0 = performance.now();
    const code = await this.code(info);
    const t1 = performance.now();
    let { container, warm } = await this.takeContainer(info);
    const t2 = performance.now();
    let sandbox!: Sandbox;
    let bridge!: SandboxBridge;
    const boot = async (c: SandboxContainer) => {
      sandbox = new Sandbox({ plugin: id, container: c, watchdog: this.deps.watchdog, onCrash: (reason) => this.crashed(id, sandbox, reason) });
      bridge = this.createBridge(info, sandbox, track);
      const init: SandboxInit = {
        protocol: SANDBOX_PROTOCOL,
        plugin: { id, version: info.version, displayName: info.displayName || id, tier: info.tier, privileged: false },
        env: this.deps.env,
        registry: this.deps.registry.snapshot,
        settings: bridge.visibleSettings(),
        context: bridge.visibleContext(),
        workbench: bridge.workbenchState(),
      };
      this.sandboxes.set(id, sandbox);
      await sandbox.start(code, init, bridge);
    };
    try {
      await boot(container);
    } catch (e) {
      this.sandboxes.delete(id);
      sandbox?.stop();
      if (!(e instanceof SpawnError) || !e.unsupported || container.mode !== "frame") throw e;
      // The frame could not start this worker: use the fallback from now on.
      this.mode = "worker";
      this.fallbackReason = e.message;
      container = this.deps.containers.worker();
      warm = false;
      await boot(container);
    }
    const t3 = performance.now();
    bridge.start();
    try {
      await sandbox.call("activate", undefined, null);
    } catch (e) {
      this.sandboxes.delete(id);
      sandbox.stop();
      throw e;
    }
    const t4 = performance.now();
    this.mode ??= container.mode;
    this.timings.push({ plugin: id, warm, mode: container.mode, totalMs: t4 - t0, fetchMs: t1 - t0, containerMs: t2 - t1, startMs: t3 - t2, activateMs: t4 - t3 });
    this.changed.emit(id);
    // Refill the spare off the critical path.
    setTimeout(() => this.warm(), 0);
  }

  private createBridge(info: PluginInfo, sandbox: Sandbox, track: <T extends Disposable>(d: T) => T): SandboxBridge {
    const d = this.deps;
    const kernel = d.kernel.forPlugin?.(info.id);
    if (!kernel) throw new AtomoError("unavailable", "the kernel port cannot relay for plugins (asPlugin)");
    return new SandboxBridge({
      plugin: info,
      kernel,
      shellKernel: d.kernel,
      registry: d.registry,
      settings: d.settings,
      context: d.context,
      commands: d.commands,
      views: d.views,
      workbench: d.workbench,
      ui: d.ui(info.id),
      track,
      remoteView: (viewId) => d.remoteView(this, info.id, viewId),
      invokeCommand: (cmd, args, invocation) => sandbox.call("command.invoke", { id: cmd, args: encodeValue(args), invocation: encodeValue(invocation) }),
      push: (m) => sandbox.push(m),
      schedule: d.schedule,
      openResourceTab: d.openResourceTab ? (options) => d.openResourceTab!(info.id, options) : undefined,
      invocationsSettled: d.invocationsSettled ? () => d.invocationsSettled!(info.id) : undefined,
    });
  }

  private crashed(id: string, sandbox: Sandbox, reason: string) {
    if (this.sandboxes.get(id) === sandbox) this.sandboxes.delete(id);
    this.deaths.set(id, reason);
    console.error(`[atomo] ${id}: sandbox ${reason}`);
    this.changed.emit(id);
    this.deps.onCrash(id, reason);
  }

  /** Orderly stop: the plugin's `deactivate` runs (2 s grace), then the sandbox is destroyed. */
  async deactivate(id: string): Promise<void> {
    const sandbox = this.sandboxes.get(id);
    if (!sandbox) return;
    this.sandboxes.delete(id);
    if (sandbox.alive) await sandbox.call("deactivate", undefined, 2000).catch(() => {});
    sandbox.stop();
    this.changed.emit(id);
  }

  /** Drop a sandbox whose activation failed or timed out (no deactivate, no crash report). */
  abort(id: string): void {
    const sandbox = this.sandboxes.get(id);
    this.sandboxes.delete(id);
    sandbox?.stop();
  }

  /** Hard kill (watchdog policy, the Plugins UI). */
  kill(id: string, reason = "was stopped"): void {
    this.sandboxes.get(id)?.kill(reason);
  }
}
