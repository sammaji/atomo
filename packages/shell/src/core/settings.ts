// Effective settings mirror: bootstrap values + `settings.changed`.

import type { Disposable } from "@atomo/sdk";
import { Emitter } from "./emitter";

export class SettingsStore {
  private values: Record<string, unknown>;
  private changed = new Emitter<{ key: string; value: unknown }>();

  constructor(
    initial: Record<string, unknown>,
    private readonly write: (key: string, value: unknown) => Promise<void>,
  ) {
    this.values = { ...initial };
  }

  get<T = unknown>(key: string): T | undefined {
    return this.values[key] as T | undefined;
  }

  all(): Readonly<Record<string, unknown>> {
    return this.values;
  }

  /** Applied from the kernel (`settings.changed`) or a full refresh. */
  apply(key: string, value: unknown): void {
    if (Object.is(this.values[key], value) || JSON.stringify(this.values[key]) === JSON.stringify(value)) return;
    this.values = { ...this.values };
    if (value === null || value === undefined) delete this.values[key];
    else this.values[key] = value;
    this.changed.emit({ key, value });
  }

  replaceAll(next: Record<string, unknown>): void {
    const keys = new Set([...Object.keys(this.values), ...Object.keys(next)]);
    for (const k of keys) this.apply(k, next[k]);
  }

  async set(key: string, value: unknown): Promise<void> {
    await this.write(key, value === undefined ? null : value);
  }

  onDidChange(keys: readonly string[] | null, listener: (key: string, value: unknown) => void): Disposable {
    const filter = keys ? new Set(keys) : null;
    return this.changed.on(({ key, value }) => {
      if (!filter || filter.has(key)) listener(key, value);
    });
  }
}
