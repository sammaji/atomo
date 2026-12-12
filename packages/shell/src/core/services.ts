// Frontend services: behaviour other plugins call, identified by a
// versioned token. A provider must declare it (`services.provides`, which the
// registry turns into the activation event `onService:<id>`); `get` activates
// the provider lazily.

import { AtomoError, type Disposable } from "@atomo/sdk";
import { Emitter } from "./emitter";
import type { RegistryStore } from "./registry";

export const SERVICE_TIMEOUT_MS = 10_000;

export class ServiceRegistry {
  private impls = new Map<string, { plugin: string; impl: unknown }>();
  private waiters = new Map<string, Array<() => void>>();
  private changed = new Emitter<string>();

  constructor(
    private readonly registry: RegistryStore,
    private readonly activate: (plugin: string, reason: string) => Promise<void>,
  ) {}

  private provider(id: string): string | undefined {
    const event = `onService:${id}`;
    return this.registry.snapshot.plugins.find((p) => p.activationEvents.includes(event) && this.registry.usable(p.id))?.id;
  }

  provide(plugin: string, id: string, impl: unknown): Disposable {
    const declared = this.registry.plugin(plugin)?.activationEvents.includes(`onService:${id}`);
    if (!declared) throw new AtomoError("forbidden", `${plugin} does not declare service ${id} in services.provides`);
    if (this.impls.has(id)) throw new AtomoError("alreadyExists", `service ${id} is already provided`);
    const entry = { plugin, impl };
    this.impls.set(id, entry);
    for (const w of this.waiters.get(id) ?? []) w();
    this.waiters.delete(id);
    this.changed.emit(id);
    return {
      dispose: () => {
        if (this.impls.get(id) !== entry) return;
        this.impls.delete(id);
        this.changed.emit(id);
      },
    };
  }

  getSync<T>(id: string): T | undefined {
    return this.impls.get(id)?.impl as T | undefined;
  }

  async get<T>(id: string): Promise<T> {
    const have = this.impls.get(id);
    if (have) return have.impl as T;
    const plugin = this.provider(id);
    if (!plugin) throw new AtomoError("not_found", `no plugin provides service ${id}`);
    const ready = new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => reject(new AtomoError("unavailable", `service ${id} was not provided within ${SERVICE_TIMEOUT_MS / 1000}s`)), SERVICE_TIMEOUT_MS);
      let list = this.waiters.get(id);
      if (!list) this.waiters.set(id, (list = []));
      list.push(() => {
        clearTimeout(timer);
        resolve();
      });
    });
    await this.activate(plugin, `onService:${id}`);
    await ready;
    return this.impls.get(id)!.impl as T;
  }

  onDidChange(listener: (id: string) => void): Disposable {
    return this.changed.on(listener);
  }
}
