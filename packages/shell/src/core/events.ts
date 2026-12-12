// Kernel event subscriptions. Each subscriber gets its own kernel
// subscription (filtered by topic prefix in Rust); `lagged` is surfaced as a
// warning rather than an unbounded queue.

import type { Disposable, KernelEvent } from "@atomo/sdk";
import type { KernelPort } from "./kernelPort";

type Message = { type: "event"; event: KernelEvent } | { type: "lagged"; missed: number | bigint };

export class EventHub {
  constructor(private readonly kernel: KernelPort) {}

  subscribe(prefixes: readonly string[], listener: (event: KernelEvent) => void): Disposable {
    let id: number | null = null;
    let disposed = false;
    this.kernel
      .stream<{ subscriptionId: number }, Message>("events.subscribe", { topics: prefixes }, (m) => {
        if (disposed) return;
        if (m.type === "event") listener(m.event);
        else console.warn(`[atomo] event subscriber lagged, missed ${String(m.missed)} event(s)`, prefixes);
      })
      .then((r) => {
        id = r.subscriptionId;
        if (disposed) void this.kernel.call("events.unsubscribe", { subscriptionId: id });
      })
      .catch((e) => console.error("[atomo] events.subscribe failed", e));
    return {
      dispose: () => {
        if (disposed) return;
        disposed = true;
        if (id !== null) void this.kernel.call("events.unsubscribe", { subscriptionId: id }).catch(() => {});
      },
    };
  }

  publish(plugin: string, topic: string, payload: unknown): Promise<void> {
    return this.kernel.call("events.publish", { plugin, topic, payload: payload ?? null });
  }
}
