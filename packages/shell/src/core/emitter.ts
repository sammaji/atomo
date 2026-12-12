// A tiny synchronous emitter returning Disposables.

import type { Disposable } from "@atomo/sdk";

export class Emitter<T> {
  private listeners = new Set<(value: T) => void>();

  on = (listener: (value: T) => void): Disposable => {
    this.listeners.add(listener);
    return { dispose: () => void this.listeners.delete(listener) };
  };

  emit(value: T): void {
    for (const l of [...this.listeners]) {
      try {
        l(value);
      } catch (e) {
        console.error("[atomo] listener failed", e);
      }
    }
  }

  get size(): number {
    return this.listeners.size;
  }
}
