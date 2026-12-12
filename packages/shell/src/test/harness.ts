// Shared test harness: a registry snapshot built from the repo's manifests the
// way the kernel builds it, and an in-memory listing.

import { readdirSync, readFileSync, existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { CommandInfo, ListingHandle, ListingSpec, ListingState, PluginInfo, RegistrySnapshot, Row } from "@atomo/sdk";

/** A path relative to this package, also under DOM test environments where `import.meta.url` isn't a file URL. */
export function packagePath(rel: string): string {
  // DOM environments replace the global `URL`, so derive the path without it.
  const here = import.meta.url.startsWith("file:") ? join(dirname(fileURLToPath(import.meta.url)), "..", "..") : process.cwd();
  return join(here, rel);
}

const pluginsDir = packagePath("../../plugins");

/** A registry snapshot from the repo's frontend-only manifests (mirrors the kernel's build). */
export function registryFromManifests(): { snapshot: RegistrySnapshot; settings: Record<string, unknown> } {
  const plugins: PluginInfo[] = [];
  const commands: CommandInfo[] = [];
  const contributions: Record<string, Array<{ plugin: string; value: unknown }>> = {};
  const settings: Record<string, unknown> = {};
  for (const dir of readdirSync(pluginsDir)) {
    const file = join(pluginsDir, dir, "atomo-plugin.json");
    if (!existsSync(file) || existsSync(join(pluginsDir, dir, "Cargo.toml"))) continue;
    const m = JSON.parse(readFileSync(file, "utf8"));
    const events = new Set<string>(m.activationEvents ?? []);
    for (const c of m.contributes?.commands ?? []) events.add(`onCommand:${c.id}`);
    for (const s of m.services?.provides ?? []) events.add(`onService:${s.id}`);
    plugins.push({
      id: m.id,
      version: m.version,
      displayName: m.displayName,
      description: m.description,
      tier: "core",
      state: "resolved",
      error: null,
      warnings: [],
      hasBackend: false,
      frontend: m.frontend?.runtime ?? null,
      dependencies: Object.keys(m.dependencies ?? {}),
      activationEvents: [...events],
    });
    for (const c of m.contributes?.commands ?? []) commands.push({ ...c, hidden: !!c.hidden, plugin: m.id, half: c.handler ?? "frontend" });
    for (const [k, schema] of Object.entries((m.contributes?.settings ?? {}) as Record<string, { default?: unknown }>)) settings[k] = schema.default;
    for (const [point, value] of Object.entries(m.contributes ?? {})) {
      if (point === "commands" || point === "settings") continue;
      (contributions[point] ??= []).push({ plugin: m.id, value });
    }
  }
  return { snapshot: { hash: "test", plugins, extensionPoints: [], contributions, commands, settings: {} }, settings };
}

/** An in-memory listing: rows named f0…fN (every 3rd a folder), sorted by the spec. */
export class MemoryListing implements ListingHandle {
  private state: ListingState = { uri: "", spec: { sort: "name", direction: "asc", directoriesFirst: true, showHidden: false, filter: "" }, listingId: null, status: "idle", error: null, generation: 0, total: 0, loaded: 0 };
  private all: Row[] = [];
  private view: Row[] = [];
  private listeners = new Set<() => void>();
  private v = 0;
  subscribe = (l: () => void) => (this.listeners.add(l), () => void this.listeners.delete(l));
  getVersion = () => this.v;
  getState = () => this.state;
  private emit() {
    this.v++;
    for (const l of this.listeners) l();
  }
  private recompute(spec: ListingSpec) {
    const rows = this.all.filter((r) => !spec.filter || r.name.includes(spec.filter));
    rows.sort((a, b) => (spec.sort === "size" ? a.size - b.size : a.name.localeCompare(b.name, undefined, { numeric: true })) * (spec.direction === "asc" ? 1 : -1));
    this.view = rows;
    this.state = { ...this.state, spec, generation: this.state.generation + 1, total: rows.length, loaded: this.all.length, status: "complete" };
    this.emit();
  }
  async open(uri: string, spec = this.state.spec) {
    this.all = Array.from({ length: 30 }, (_, i) => ({ id: i + 1, name: `f${i}`, kind: i % 3 === 0 ? "directory" : "file", size: 100 - i, modified: 0, hidden: false }) as Row);
    this.state = { ...this.state, uri, listingId: 1, generation: 0 };
    this.recompute(spec);
  }
  close() {}
  async setSpec(spec: ListingSpec) {
    this.recompute(spec);
  }
  async find(prefix: string, from: number) {
    for (let k = 0; k < this.view.length; k++) {
      const i = (from + k) % this.view.length;
      if (this.view[i]!.name.startsWith(prefix)) return i;
    }
    return null;
  }
  getRow(i: number) {
    const row = this.view[i];
    return row ? { row, fresh: true } : undefined;
  }
  hasRange() {
    return true;
  }
  ensure() {}
  async rows(start: number, end: number) {
    return this.view.slice(start, end);
  }
  nextReset() {
    return Promise.resolve(this.state);
  }
  indexOfId(id: number) {
    const i = this.view.findIndex((r) => r.id === id);
    return i < 0 ? undefined : i;
  }
}

