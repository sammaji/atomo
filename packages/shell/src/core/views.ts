// Registered components for contributions (views, layouts, location views,
// component toolbar/status items, sidebar sections). Declared in manifests,
// bound at runtime.

import { AtomoError, type Disposable } from "@atomo/sdk";
import type { ComponentType } from "react";
import { Emitter } from "./emitter";

export class ComponentRegistry<P> {
  private entries = new Map<string, { plugin: string; component: ComponentType<P> }>();
  private changed = new Emitter<string>();

  constructor(private readonly kind: string) {}

  register(plugin: string, id: string, component: ComponentType<P>, owner?: string): Disposable {
    if (owner && owner !== plugin) throw new AtomoError("forbidden", `${plugin} cannot register ${this.kind} ${id}: declared by ${owner}`);
    if (this.entries.has(id)) throw new AtomoError("alreadyExists", `${this.kind} ${id} is already registered`);
    const entry = { plugin, component };
    this.entries.set(id, entry);
    this.changed.emit(id);
    return {
      dispose: () => {
        if (this.entries.get(id) !== entry) return;
        this.entries.delete(id);
        this.changed.emit(id);
      },
    };
  }

  get(id: string): ComponentType<P> | undefined {
    return this.entries.get(id)?.component;
  }

  onDidChange(listener: (id: string) => void): Disposable {
    return this.changed.on(listener);
  }
}
