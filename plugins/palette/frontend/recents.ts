// A persisted most-recently-used list (recent locations, recent commands).

import type { PluginContext } from "@atomo/sdk";
import { pushRecent } from "./model";

export class Recents {
  private items: string[] = [];
  private saveTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(
    private readonly ctx: PluginContext,
    private readonly key: string,
    private readonly cap: () => number,
    private readonly same: (a: string, b: string) => boolean = (a, b) => a === b,
  ) {}

  async load(): Promise<void> {
    try {
      const stored = await this.ctx.storage.get<unknown>(this.key);
      if (Array.isArray(stored)) this.items = stored.filter((x): x is string => typeof x === "string").slice(0, this.cap());
    } catch (e) {
      this.ctx.log.warn(`could not load ${this.key}`, e);
    }
  }

  list(): readonly string[] {
    return this.items;
  }

  push(value: string): void {
    if (this.items[0] !== undefined && this.same(this.items[0], value)) return;
    this.items = pushRecent(this.items, value, this.cap(), this.same);
    this.save();
  }

  clear(): void {
    this.items = [];
    this.save();
  }

  private save() {
    if (this.saveTimer) clearTimeout(this.saveTimer);
    this.saveTimer = setTimeout(() => {
      void this.ctx.storage.set(this.key, this.items).catch((e) => this.ctx.log.warn(`could not save ${this.key}`, e));
    }, 500);
  }
}
