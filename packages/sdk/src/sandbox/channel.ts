// The sandbox side of the port: requests to the host bridge, calls
// from the host, function handles for callbacks the host may invoke, and
// heartbeat replies.

import { AtomoError } from "../types";
import { encodeValue, toWireError, type HostCallOp, type HostToSandbox, type PushMessage, type SandboxToHost } from "./protocol";

type AnyFn = (...args: unknown[]) => unknown;

export interface ChannelHandlers {
  call(op: HostCallOp, params: unknown): unknown;
  push(message: PushMessage): void;
}

/** Outgoing messages that may carry function handles get a sequence number (see `release`). */
type Outgoing = SandboxToHost & { seq?: number };

export class SandboxChannel {
  private nextId = 1;
  private seq = 0;
  private pending = new Map<number, { resolve(v: unknown): void; reject(e: unknown): void }>();
  private fns = new Map<number, AnyFn>();
  private fnIds = new WeakMap<AnyFn, number>();
  /** Last message sequence that carried each handle; a release only counts for what the host had seen. */
  private lastSent = new Map<number, number>();
  private nextFn = 1;
  private handlers: ChannelHandlers | null = null;

  constructor(private readonly port: MessagePort) {
    port.onmessage = (e: MessageEvent<HostToSandbox>) => this.onMessage(e.data);
  }

  setHandlers(handlers: ChannelHandlers): void {
    this.handlers = handlers;
  }

  /** Encode for the port; functions become handles stamped with the next sequence number. */
  encode(value: unknown): unknown {
    const seq = this.seq + 1;
    return encodeValue(value, (f) => {
      let id = this.fnIds.get(f);
      if (id === undefined) {
        id = this.nextFn++;
        this.fnIds.set(f, id);
        this.fns.set(id, f);
      }
      this.lastSent.set(id, seq);
      return id;
    });
  }

  post(message: Outgoing): void {
    this.seq += 1;
    this.port.postMessage({ ...message, seq: this.seq });
  }

  request<T = unknown>(op: string, params?: unknown): Promise<T> {
    const id = this.nextId++;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, { resolve: resolve as (v: unknown) => void, reject });
      this.post({ t: "req", id, op, params: this.encode(params) });
    });
  }

  /** Number of live function handles (diagnostics and tests). */
  get handleCount(): number {
    return this.fns.size;
  }

  private onMessage(m: HostToSandbox & { seq?: number }) {
    if (!m || typeof m !== "object") return;
    switch (m.t) {
      case "res": {
        const p = this.pending.get(m.id);
        if (!p) return;
        this.pending.delete(m.id);
        if (m.ok) p.resolve(m.value);
        else p.reject(new AtomoError(m.error.code, m.error.message));
        return;
      }
      case "call": {
        const handlers = this.handlers;
        Promise.resolve()
          .then(() => {
            if (!handlers) throw new AtomoError("unavailable", "sandbox not started");
            return handlers.call(m.op, m.params);
          })
          .then(
            (value) => this.post({ t: "callResult", id: m.id, ok: true, value: this.encode(value) }),
            (e) => this.post({ t: "callResult", id: m.id, ok: false, error: toWireError(e) }),
          );
        return;
      }
      case "invoke": {
        const fn = this.fns.get(m.fn);
        const run = () => {
          if (!fn) throw new AtomoError("not_found", `callback ${m.fn} was released`);
          return fn(...(Array.isArray(m.args) ? m.args : []));
        };
        if (m.call === undefined) {
          try {
            const r = run();
            if (r instanceof Promise) r.catch((e) => console.error("[atomo] callback failed", e));
          } catch (e) {
            console.error("[atomo] callback failed", e);
          }
          return;
        }
        const call = m.call;
        Promise.resolve()
          .then(run)
          .then(
            (value) => this.post({ t: "invokeResult", call, ok: true, value: this.encode(value) }),
            (e) => this.post({ t: "invokeResult", call, ok: false, error: toWireError(e) }),
          );
        return;
      }
      case "release": {
        const upTo = m.seq;
        for (const id of m.fns) {
          if ((this.lastSent.get(id) ?? 0) > upTo) continue; // re-sent since: still in use
          const f = this.fns.get(id);
          this.fns.delete(id);
          this.lastSent.delete(id);
          if (f) this.fnIds.delete(f);
        }
        return;
      }
      case "ping":
        this.port.postMessage({ t: "pong", n: m.n });
        return;
      case "push":
        this.handlers?.push(m);
        return;
    }
  }
}
