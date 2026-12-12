// The frontend plugin host.
//
// In-realm halves are ES modules bundled with the shell and code-split per
// plugin; nothing is imported until an activation event fires: `onStartup`
// (before first paint), `onStartupFinished` (idle, after paint),
// `onCommand:<id>`, `onService:<id>`, and the host's own render-driven events
// `onView:<id>` / `onLocationView:<id>` (rendering a contribution activates
// its plugin). Activation has a 10 s timeout. Every registration goes into
// the plugin's ledger and is disposed on deactivation, whatever the plugin
// forgot. States are reported to the kernel (`plugins.reportFrontendState`).
//
// Sandboxed halves (`frontend.runtime == "sandbox"`, any tier) go through the
// same lifecycle; the `sandbox` runtime starts them in their own sandbox and
// their registrations land in the same ledger. They never activate on
// `onStartup`, so startup runs no third-party code.

import { AtomoError, disposeAll, type Disposable, type PluginContext, type PluginInfo, type PluginModule } from "@atomo/sdk";
import { Emitter } from "../core/emitter";
import type { RegistryStore } from "../core/registry";

export const ACTIVATION_TIMEOUT_MS = 10_000;
export const DEACTIVATION_GRACE_MS = 2_000;

export type ModuleLoader = () => Promise<{ default: PluginModule } | PluginModule>;

export type FrontendState = "inactive" | "activating" | "active" | "failed";

interface Instance {
  state: FrontendState;
  error: string | null;
  pending: Promise<void> | null;
  ledger: Set<Disposable>;
  module: PluginModule | null;
  ctx: PluginContext | null;
}

/** The sandbox runtime (`sandbox/host.ts`), as the plugin host sees it. */
export interface SandboxRuntime {
  activate(plugin: PluginInfo, track: <T extends Disposable>(d: T) => T): Promise<void>;
  deactivate(id: string): Promise<void>;
  /** Drop a sandbox whose activation failed or timed out. */
  abort(id: string): void;
}

export interface PluginHostDeps {
  registry: RegistryStore;
  loaders: ReadonlyMap<string, ModuleLoader>;
  /** Runs `frontend.runtime == "sandbox"` halves; without it they are unavailable. */
  sandbox?: SandboxRuntime;
  /** Build the plugin's context; `track` records into its ledger. */
  createContext(plugin: PluginInfo, track: <T extends Disposable>(d: T) => T): PluginContext;
  report(id: string, state: "activating" | "active" | "failed" | "resolved", error: string | null): void;
  timeoutMs?: number;
}

function withTimeout<T>(p: Promise<T>, ms: number, what: string): Promise<T> {
  return new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new AtomoError("timeout", `${what} timed out after ${ms / 1000}s`)), ms);
    p.then(
      (v) => {
        clearTimeout(t);
        resolve(v);
      },
      (e) => {
        clearTimeout(t);
        reject(e);
      },
    );
  });
}

export class PluginHost {
  private instances = new Map<string, Instance>();
  private changed = new Emitter<string>();

  constructor(private readonly deps: PluginHostDeps) {}

  /** Usable plugins with a frontend half (in-realm or sandboxed). */
  frontendPlugins(): PluginInfo[] {
    return this.deps.registry.snapshot.plugins.filter((p) => (p.frontend === "in-realm" || p.frontend === "sandbox") && this.deps.registry.usable(p.id));
  }

  hasModule(id: string): boolean {
    return this.deps.loaders.has(id) || this.deps.registry.plugin(id)?.frontend === "sandbox";
  }

  private instance(id: string): Instance {
    let inst = this.instances.get(id);
    if (!inst) {
      inst = { state: "inactive", error: null, pending: null, ledger: new Set(), module: null, ctx: null };
      this.instances.set(id, inst);
    }
    return inst;
  }

  state(id: string): { state: FrontendState; error: string | null } {
    const inst = this.instances.get(id);
    return { state: inst?.state ?? "inactive", error: inst?.error ?? null };
  }

  /** The active plugin's context (for rendering its contributions). */
  context(id: string): PluginContext | null {
    return this.instances.get(id)?.ctx ?? null;
  }

  onDidChange(listener: (id: string) => void): Disposable {
    return this.changed.on(listener);
  }

  private set(id: string, inst: Instance, state: FrontendState, error: string | null) {
    inst.state = state;
    inst.error = error;
    this.changed.emit(id);
  }

  /** Activate a plugin's frontend half (and its frontend dependencies first). Idempotent. */
  activate(id: string, reason = "api"): Promise<void> {
    const inst = this.instance(id);
    if (inst.state === "active") return Promise.resolve();
    if (inst.pending) return inst.pending;
    const info = this.deps.registry.plugin(id);
    if (!info || !this.deps.registry.usable(id)) {
      return Promise.reject(new AtomoError("unavailable", `${id} is ${info?.state ?? "not installed"}`));
    }
    if (info.frontend !== "in-realm" && info.frontend !== "sandbox") {
      return Promise.resolve(); // backend-only or declarative: nothing to run here
    }
    if (info.frontend === "sandbox" && !this.deps.sandbox) {
      return Promise.reject(new AtomoError("unavailable", `${id}: sandboxed frontends are not supported by this shell`));
    }
    inst.pending = this.doActivate(info, inst, reason).finally(() => {
      inst.pending = null;
    });
    return inst.pending;
  }

  private async doActivate(info: PluginInfo, inst: Instance, reason: string): Promise<void> {
    const id = info.id;
    for (const dep of info.dependencies) {
      const d = this.deps.registry.plugin(dep);
      if (d?.frontend === "in-realm") await this.activate(dep, `dependency of ${id}`);
    }
    this.set(id, inst, "activating", null);
    this.deps.report(id, "activating", null);
    const timeout = this.deps.timeoutMs ?? ACTIVATION_TIMEOUT_MS;
    const track = <T extends Disposable>(d: T): T => {
      inst.ledger.add(d);
      const dispose = d.dispose.bind(d);
      // Disposing by hand also removes it from the ledger.
      (d as Disposable).dispose = () => {
        inst.ledger.delete(d);
        dispose();
      };
      return d;
    };
    try {
      const sandbox = info.frontend === "sandbox" ? this.deps.sandbox : undefined;
      const loader = this.deps.loaders.get(id);
      if (!sandbox && !loader) throw new AtomoError("not_found", `frontend module of ${id} is not bundled with this shell`);
      const run = async () => {
        if (sandbox) {
          await sandbox.activate(info, track);
          return;
        }
        const loaded = await loader!();
        const module = ("default" in loaded ? loaded.default : loaded) as PluginModule;
        if (!module || typeof module.activate !== "function") throw new AtomoError("invalidPlugin", `${id}: default export is not definePlugin({ activate })`);
        inst.module = module;
        inst.ctx = this.deps.createContext(info, track);
        await module.activate(inst.ctx);
      };
      await withTimeout(run(), timeout, `activating ${id} (${reason})`);
      this.set(id, inst, "active", null);
      this.deps.report(id, "active", null);
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      console.error(`[atomo] ${id} failed to activate (${reason}):`, e);
      if (info.frontend === "sandbox") this.deps.sandbox?.abort(id);
      disposeAll(inst.ledger);
      inst.ledger.clear();
      inst.ctx = null;
      this.set(id, inst, "failed", message);
      this.deps.report(id, "failed", message);
      throw e instanceof AtomoError ? e : new AtomoError("activationFailed", `${id}: ${message}`);
    }
  }

  /** Activate every usable plugin that declares `event` (`onStartup`, `onStartupFinished`, …). */
  async activateByEvent(event: string): Promise<void> {
    const targets = this.frontendPlugins().filter(
      (p) =>
        !(event === "onStartup" && p.frontend === "sandbox") &&
        (p.activationEvents.includes(event) ||
          (event === "onStartupFinished" && p.activationEvents.includes("*")) ||
          // Dev tier exists only through `--dev-plugins`: start the half under
          // development after first paint, so activation errors and hot reloads
          // show without opening its view. Every other tier stays lazy.
          (event === "onStartupFinished" && p.tier === "dev" && p.frontend === "sandbox")),
    );
    await Promise.allSettled(targets.map((p) => this.activate(p.id, event)));
  }

  async deactivate(id: string): Promise<void> {
    const inst = this.instances.get(id);
    if (!inst || inst.state === "inactive") return;
    if (inst.pending) await inst.pending.catch(() => {});
    // Dependents first.
    for (const p of this.deps.registry.snapshot.plugins) {
      if (p.dependencies.includes(id) && this.instances.get(p.id)?.state === "active") await this.deactivate(p.id);
    }
    try {
      if (inst.module?.deactivate) await withTimeout(Promise.resolve(inst.module.deactivate()), DEACTIVATION_GRACE_MS, `deactivating ${id}`);
      if (this.deps.registry.plugin(id)?.frontend === "sandbox") await this.deps.sandbox?.deactivate(id);
    } catch (e) {
      console.error(`[atomo] ${id} deactivate failed`, e);
    }
    disposeAll(inst.ledger);
    inst.ledger.clear();
    inst.module = null;
    inst.ctx = null;
    this.set(id, inst, "inactive", null);
    this.deps.report(id, "resolved", null);
  }

  /**
   * A running half died outside its control (a sandbox killed by the
   * watchdog): roll back its registrations and mark it failed, so its views
   * show the attributed error card until the user retries.
   */
  fail(id: string, message: string): void {
    const inst = this.instances.get(id);
    if (!inst || inst.state === "inactive" || inst.state === "failed") return;
    disposeAll(inst.ledger);
    inst.ledger.clear();
    inst.module = null;
    inst.ctx = null;
    this.set(id, inst, "failed", message);
    this.deps.report(id, "failed", message);
  }

  /** Active plugins that depend on `id`, directly or not (they go down with it). */
  private activeDependents(id: string, seen = new Set<string>()): string[] {
    for (const p of this.deps.registry.snapshot.plugins) {
      if (seen.has(p.id) || !p.dependencies.includes(id) || this.instances.get(p.id)?.state !== "active") continue;
      seen.add(p.id);
      this.activeDependents(p.id, seen);
    }
    return [...seen];
  }

  /**
   * Restart a plugin's half after the kernel reloaded it: a half that was
   * running (or had failed) is torn down and activated again, a sandboxed one
   * with its fresh bundle, and so are the dependents that went down with it.
   * Inactive halves stay inactive. Returns whether the plugin was re-activated.
   */
  async reload(id: string): Promise<boolean> {
    const inst = this.instances.get(id);
    const frontend = this.deps.registry.plugin(id)?.frontend;
    if (!inst || inst.state === "inactive" || (frontend !== "in-realm" && frontend !== "sandbox")) return false;
    const dependents = this.activeDependents(id);
    await this.deactivate(id);
    if (!this.deps.registry.usable(id)) return false;
    await this.activate(id, "reload");
    await Promise.allSettled(dependents.map((d) => this.activate(d, `${id} reloaded`)));
    return true;
  }

  /** After a registry rebuild: tear down halves that are no longer usable. */
  async reconcile(): Promise<void> {
    for (const [id, inst] of this.instances) {
      if (inst.state !== "inactive" && !this.deps.registry.usable(id)) await this.deactivate(id);
    }
  }

  /** Ledger size (tests and the Plugins UI). */
  ledgerSize(id: string): number {
    return this.instances.get(id)?.ledger.size ?? 0;
  }
}
