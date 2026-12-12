// The registry snapshot mirror: immutable, replaced wholesale on
// `registry.changed`. Everything UI-visible is computed from it.

import type { CommandInfo, Disposable, PluginInfo, RegistrySnapshot } from "@atomo/sdk";
import { Emitter } from "./emitter";

export class RegistryStore {
  private snap: RegistrySnapshot;
  private commandsById = new Map<string, CommandInfo>();
  private pluginsById = new Map<string, PluginInfo>();
  private changed = new Emitter<RegistrySnapshot>();

  constructor(snapshot: RegistrySnapshot) {
    this.snap = snapshot;
    this.index();
  }

  get snapshot(): RegistrySnapshot {
    return this.snap;
  }

  get hash(): string {
    return this.snap.hash;
  }

  replace(snapshot: RegistrySnapshot): void {
    if (snapshot.hash === this.snap.hash) return;
    this.snap = snapshot;
    this.index();
    this.changed.emit(snapshot);
  }

  onDidChange(listener: (s: RegistrySnapshot) => void): Disposable {
    return this.changed.on(listener);
  }

  private index() {
    this.commandsById = new Map(this.snap.commands.map((c) => [c.id, c]));
    this.pluginsById = new Map(this.snap.plugins.map((p) => [p.id, p]));
  }

  command(id: string): CommandInfo | undefined {
    return this.commandsById.get(id);
  }

  plugin(id: string): PluginInfo | undefined {
    return this.pluginsById.get(id);
  }

  /** Usable = resolved by the registry build (not invalid/unresolved/disabled). */
  usable(id: string): boolean {
    const p = this.pluginsById.get(id);
    return !!p && p.state !== "invalid" && p.state !== "unresolved" && p.state !== "disabled";
  }

  contributions<T = unknown>(point: string): ReadonlyArray<{ plugin: string; value: T }> {
    return (this.snap.contributions[point] ?? []) as ReadonlyArray<{ plugin: string; value: T }>;
  }

  /** Contributions whose value is an array, flattened with their plugin. */
  items<T>(point: string): Array<{ plugin: string; value: T }> {
    const out: Array<{ plugin: string; value: T }> = [];
    for (const c of this.contributions<unknown>(point)) {
      if (Array.isArray(c.value)) for (const v of c.value) out.push({ plugin: c.plugin, value: v as T });
    }
    return out;
  }

  displayName(pluginId: string): string {
    return this.pluginsById.get(pluginId)?.displayName || pluginId;
  }
}
