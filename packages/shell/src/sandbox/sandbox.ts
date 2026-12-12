// One running sandbox: a plugin's frontend half in its container, the host
// end of its MessagePort, the bridge bound to its identity, the heartbeat
// watchdog, function stubs and the Remote DOM roots of its views.

import { RemoteReceiver } from "@remote-dom/core/receivers";
import { AtomoError } from "@atomo/sdk";
import {
  SANDBOX_PROTOCOL,
  decodeValue,
  encodeValue,
  toWireError,
  type HostCallOp,
  type HostToSandbox,
  type PushMessage,
  type SandboxInit,
  type SandboxToHost,
  type WireError,
} from "@atomo/sdk/sandbox-protocol";
import type { SandboxBridge } from "./bridge";
import type { SandboxContainer } from "./containers";
import { MalformedRecords, sanitizeRecords } from "./sanitize";

export interface WatchdogOptions {
  /** Ping interval. */
  heartbeatMs: number;
  /** No pong for this long: the sandbox is killed. */
  unresponsiveMs: number;
}

export const DEFAULT_WATCHDOG: WatchdogOptions = { heartbeatMs: 1000, unresponsiveMs: 5000 };
export const CALL_TIMEOUT_MS = 10_000;

type AnyFn = (...args: unknown[]) => unknown;

/** A Remote DOM root: one mounted view instance. */
export class RemoteRoot {
  readonly receiver: RemoteReceiver;
  private error: Error | null = null;
  private listeners = new Set<() => void>();

  constructor(
    readonly id: number,
    readonly viewId: string,
    private readonly owner: Sandbox,
  ) {
    this.receiver = new RemoteReceiver({ retain: (v) => owner.retain(v), release: (v) => owner.release(v) });
  }

  subscribe = (l: () => void): (() => void) => {
    this.listeners.add(l);
    return () => void this.listeners.delete(l);
  };

  getError = (): Error | null => this.error;

  fail(error: Error): void {
    if (this.error) return;
    this.error = error;
    for (const l of [...this.listeners]) l();
  }

  update(props: unknown): void {
    void this.owner.call("view.update", { root: this.id, props: encodeValue(props) }).catch(() => {});
  }

  unmount(): void {
    this.owner.unmountRoot(this);
  }

  /** The element a remote node ID names (for sanitizing property updates). */
  tagOf = (id: string): string | undefined => {
    const node = this.receiver.get({ id } as never) as { element?: string } | undefined;
    return node?.element;
  };
}

export interface SandboxOptions {
  plugin: string;
  container: SandboxContainer;
  watchdog?: WatchdogOptions;
  /** Called once when the sandbox dies (watchdog, crash, protocol violation). Not called for `stop()`. */
  onCrash(reason: string): void;
  /** rAF-style scheduler for applying remote mutations. */
  frame?(fn: () => void): void;
}

export class Sandbox {
  readonly plugin: string;
  readonly container: SandboxContainer;
  bridge: SandboxBridge | null = null;
  private port: MessagePort | null = null;
  private nextCall = 1;
  private calls = new Map<number, { resolve(v: unknown): void; reject(e: unknown): void; timer: ReturnType<typeof setTimeout> | null }>();
  private invokes = new Map<number, { resolve(v: unknown): void; reject(e: unknown): void }>();
  private nextInvoke = 1;
  private stubs = new Map<number, AnyFn>();
  private stubIds = new WeakMap<AnyFn, number>();
  private refs = new Map<number, number>();
  private toRelease = new Set<number>();
  private lastSeq = 0;
  private roots = new Map<number, RemoteRoot>();
  private nextRoot = 1;
  private pendingMutations: Array<{ root: number; records: unknown }> = [];
  private flushScheduled = false;
  private heartbeat: ReturnType<typeof setInterval> | null = null;
  private lastPong = 0;
  private ping = 0;
  private dead: string | null = null;
  private hello: { resolve(): void; reject(e: unknown): void } | null = null;
  private readonly opts: SandboxOptions;
  /** Statistics for the self-test and the Plugins UI. */
  readonly stats = { requests: 0, refused: 0, mutations: 0, droppedBatches: 0, maxPongMs: 0 };

  constructor(opts: SandboxOptions) {
    this.opts = opts;
    this.plugin = opts.plugin;
    this.container = opts.container;
  }

  get alive(): boolean {
    return this.dead === null;
  }

  get deathReason(): string | null {
    return this.dead;
  }

  /** Load the plugin's code into the container and wait for its runtime to say hello. */
  async start(code: string, init: SandboxInit, bridge: SandboxBridge): Promise<void> {
    this.bridge = bridge;
    const channel = new MessageChannel();
    this.port = channel.port1;
    this.port.onmessage = (e: MessageEvent<SandboxToHost & { seq?: number }>) => this.onMessage(e.data);
    const hello = new Promise<void>((resolve, reject) => (this.hello = { resolve, reject }));
    await this.container.load(code, init, channel.port2, this.plugin);
    await withTimeout(hello, CALL_TIMEOUT_MS, `${this.plugin} did not start`);
    this.startWatchdog();
  }

  private startWatchdog() {
    const { heartbeatMs, unresponsiveMs } = this.opts.watchdog ?? DEFAULT_WATCHDOG;
    this.lastPong = performance.now();
    this.heartbeat = setInterval(() => {
      if (!this.port || this.dead) return;
      const silent = performance.now() - this.lastPong;
      if (silent > unresponsiveMs) {
        this.kill(`stopped responding for ${Math.round(silent)} ms and was stopped`);
        return;
      }
      this.port.postMessage({ t: "ping", n: ++this.ping } satisfies HostToSandbox);
    }, heartbeatMs);
  }

  /** Host → sandbox call (activate, commands, views). */
  call(op: HostCallOp, params?: unknown, timeoutMs: number | null = CALL_TIMEOUT_MS): Promise<unknown> {
    if (this.dead || !this.port) return Promise.reject(new AtomoError("unavailable", `${this.plugin}: sandbox ${this.dead ?? "not started"}`));
    const id = this.nextCall++;
    return new Promise((resolve, reject) => {
      const timer = timeoutMs === null ? null : setTimeout(() => {
        this.calls.delete(id);
        reject(new AtomoError("timeout", `${this.plugin}: ${op} timed out`));
      }, timeoutMs);
      this.calls.set(id, { resolve, reject, timer });
      this.post({ t: "call", id, op, params });
    });
  }

  push(message: PushMessage): void {
    if (this.dead || !this.port) return;
    this.post(message);
  }

  private post(message: HostToSandbox) {
    try {
      this.port?.postMessage(message);
    } catch (e) {
      console.error(`[atomo] ${this.plugin}: could not post to the sandbox`, e);
    }
  }

  // -------------------------------------------------------------------------
  // Function handles: stubs on this side, refcounted by the receivers.

  stub(id: number): AnyFn {
    let f = this.stubs.get(id);
    if (!f) {
      f = (...args: unknown[]) => this.invoke(id, args);
      this.stubs.set(id, f);
      this.stubIds.set(f, id);
    }
    return f;
  }

  private invoke(fn: number, args: unknown[]): Promise<unknown> {
    if (this.dead) return Promise.reject(new AtomoError("unavailable", `${this.plugin}: sandbox ${this.dead}`));
    const call = this.nextInvoke++;
    return new Promise((resolve, reject) => {
      this.invokes.set(call, { resolve, reject });
      // Host values (events, DOM nodes) never cross: plain data only.
      this.post({ t: "invoke", fn, args: args.map((a) => encodeValue(a)), call });
    });
  }

  private walkStubs(value: unknown, visit: (id: number) => void, depth = 0) {
    if (depth > 8 || !value) return;
    if (typeof value === "function") {
      const id = this.stubIds.get(value as AnyFn);
      if (id !== undefined) visit(id);
      return;
    }
    if (typeof value !== "object") return;
    for (const v of Array.isArray(value) ? value : Object.values(value as object)) this.walkStubs(v, visit, depth + 1);
  }

  retain(value: unknown): void {
    this.walkStubs(value, (id) => {
      this.refs.set(id, (this.refs.get(id) ?? 0) + 1);
      this.toRelease.delete(id);
    });
  }

  release(value: unknown): void {
    this.walkStubs(value, (id) => {
      const n = (this.refs.get(id) ?? 1) - 1;
      if (n > 0) {
        this.refs.set(id, n);
        return;
      }
      this.refs.delete(id);
      this.toRelease.add(id);
    });
    if (this.toRelease.size) queueMicrotask(() => this.flushReleases());
  }

  private flushReleases() {
    if (!this.toRelease.size) return;
    const fns = [...this.toRelease].filter((id) => !this.refs.has(id));
    this.toRelease.clear();
    for (const id of fns) {
      const f = this.stubs.get(id);
      this.stubs.delete(id);
      if (f) this.stubIds.delete(f);
    }
    if (fns.length) this.post({ t: "release", fns, seq: this.lastSeq });
  }

  /** Live function handles held by the host (diagnostics). */
  get stubCount(): number {
    return this.stubs.size;
  }

  // -------------------------------------------------------------------------
  // Views

  /** `slot` tells the view where it is shown (`tabViewProps` needs `tab`). */
  async mountView(viewId: string, props: unknown, slot = ""): Promise<RemoteRoot> {
    const root = new RemoteRoot(this.nextRoot++, viewId, this);
    this.roots.set(root.id, root);
    try {
      await this.call("view.mount", { root: root.id, viewId, slot, props: encodeValue(props) });
    } catch (e) {
      this.roots.delete(root.id);
      throw e;
    }
    return root;
  }

  unmountRoot(root: RemoteRoot): void {
    if (!this.roots.delete(root.id)) return;
    // The receiver goes away with its tree: drop the handles it held.
    const stack: unknown[] = [...(root.receiver.root.children as readonly unknown[])];
    while (stack.length) {
      const node = stack.pop() as { properties?: unknown; eventListeners?: unknown; children?: readonly unknown[] };
      if (node.properties) this.release(node.properties);
      if (node.eventListeners) this.release(node.eventListeners);
      if (node.children) stack.push(...node.children);
    }
    if (!this.dead) void this.call("view.unmount", { root: root.id }).catch(() => {});
  }

  private scheduleFlush() {
    if (this.flushScheduled) return;
    this.flushScheduled = true;
    const run = () => {
      if (!this.flushScheduled) return;
      this.flushScheduled = false;
      this.flushMutations();
    };
    if (this.opts.frame) this.opts.frame(run);
    else if (typeof requestAnimationFrame === "function") {
      // rAF never fires in an occluded window; don't let that stall the UI forever.
      requestAnimationFrame(run);
      setTimeout(run, 100);
    } else setTimeout(run, 0);
  }

  /** Apply queued mutations: one batch per animation frame. */
  flushMutations(): void {
    const batch = this.pendingMutations;
    this.pendingMutations = [];
    for (const { root: rootId, records } of batch) {
      const root = this.roots.get(rootId);
      if (!root || root.getError()) continue;
      try {
        const clean = sanitizeRecords(records, root.tagOf);
        const decoded = decodeValue(clean, (id) => this.stub(id)) as Parameters<RemoteReceiver["connection"]["mutate"]>[0];
        root.receiver.connection.mutate(decoded);
        this.stats.mutations += clean.length;
      } catch (e) {
        this.stats.droppedBatches += 1;
        const message = e instanceof MalformedRecords ? e.message : `could not apply remote UI update: ${String(e)}`;
        console.error(`[atomo] ${this.plugin}: ${message}`);
        root.fail(new AtomoError("invalidRemoteUi", message));
      }
    }
  }

  // -------------------------------------------------------------------------
  // Messages from the sandbox

  private onMessage(m: SandboxToHost & { seq?: number }) {
    if (!m || typeof m !== "object" || this.dead) return;
    if (typeof m.seq === "number" && m.seq > this.lastSeq) this.lastSeq = m.seq;
    switch (m.t) {
      case "hello":
        if (m.protocol !== SANDBOX_PROTOCOL) {
          this.hello?.reject(new AtomoError("incompatible", `${this.plugin} speaks sandbox protocol ${String(m.protocol)}, not ${SANDBOX_PROTOCOL}`));
        } else this.hello?.resolve();
        this.hello = null;
        return;
      case "pong":
        this.stats.maxPongMs = Math.max(this.stats.maxPongMs, performance.now() - this.lastPong);
        this.lastPong = performance.now();
        return;
      case "req":
        this.onRequest(m.id, m.op, m.params);
        return;
      case "callResult": {
        const c = this.calls.get(m.id);
        if (!c) return;
        this.calls.delete(m.id);
        if (c.timer) clearTimeout(c.timer);
        if (m.ok) c.resolve(decodeValue(m.value));
        else c.reject(wireError(m.error));
        return;
      }
      case "invokeResult": {
        const c = this.invokes.get(m.call);
        if (!c) return;
        this.invokes.delete(m.call);
        if (m.ok) c.resolve(decodeValue(m.value));
        else c.reject(wireError(m.error));
        return;
      }
      case "mutate":
        this.pendingMutations.push({ root: m.root, records: m.records });
        this.scheduleFlush();
        return;
      case "viewError":
        this.roots.get(m.root)?.fail(wireError(m.error));
        return;
    }
  }

  private onRequest(id: unknown, op: unknown, params: unknown) {
    if (typeof id !== "number") return;
    this.stats.requests += 1;
    const bridge = this.bridge;
    Promise.resolve()
      .then(() => {
        if (!bridge) throw new AtomoError("unavailable", "no bridge");
        // Handles in params become stubs (notification actions); the bridge validates the rest.
        return bridge.handle(op, decodeValue(params, (fn) => this.stub(fn)));
      })
      .then(
        (value) => this.post({ t: "res", id, ok: true, value: encodeValue(value) }),
        (e) => {
          if ((e as { code?: string })?.code === "forbidden") this.stats.refused += 1;
          this.post({ t: "res", id, ok: false, error: toWireError(e) });
        },
      );
  }

  // -------------------------------------------------------------------------
  // Lifecycle

  /** Hard kill by the host (watchdog, protocol violation). Reports a crash. */
  kill(reason: string): void {
    if (this.dead) return;
    this.teardown(reason);
    this.opts.onCrash(reason);
  }

  /** Orderly stop (deactivation): no crash report. */
  stop(): void {
    if (this.dead) return;
    this.teardown("stopped");
  }

  private teardown(reason: string) {
    this.dead = reason;
    if (this.heartbeat) clearInterval(this.heartbeat);
    this.heartbeat = null;
    this.container.terminate();
    this.port?.close();
    this.port = null;
    this.bridge?.dispose();
    const error = new AtomoError("unavailable", `${this.plugin} ${reason}`);
    for (const c of this.calls.values()) {
      if (c.timer) clearTimeout(c.timer);
      c.reject(error);
    }
    this.calls.clear();
    for (const c of this.invokes.values()) c.reject(error);
    this.invokes.clear();
    this.hello?.reject(error);
    for (const root of this.roots.values()) root.fail(error);
    this.roots.clear();
  }
}

function wireError(e: WireError | undefined): AtomoError {
  return new AtomoError(e?.code ?? "internal", e?.message ?? "error");
}

function withTimeout<T>(p: Promise<T>, ms: number, what: string): Promise<T> {
  return new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new AtomoError("timeout", `${what} within ${ms / 1000}s`)), ms);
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

