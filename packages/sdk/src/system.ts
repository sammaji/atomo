// `ctx.exec`, `ctx.vfs` and `ctx.auth` over any transport that can call a
// kernel API method, stream one, and cancel a stream. The in-realm host and
// the sandbox port both build these from the same code, so argument shaping,
// paging, base64 and cancellation behave identically on both sides.

import type { DiskUsageEvent, DiskUsageResult, ExecRunResult, VfsEntry, VfsReadResult } from "./protocol";
import { AtomoError, type AuthApi, type ExecApi, type VfsApi, type VfsListPage } from "./types";

export interface SystemPort {
  call<T>(method: string, params: Record<string, unknown>): Promise<T>;
  /** A streaming method: events (the first is `{ type: "started", subscriptionId }`) arrive on `onEvent`. */
  stream<T, E>(method: string, params: Record<string, unknown>, onEvent: (event: E) => void): Promise<T>;
  /** Stop a stream this plugin started. */
  cancel(subscriptionId: number): Promise<void>;
}

type StreamEvent = { type: "started"; subscriptionId: number } | { type: string };

const cancelled = () => new AtomoError("cancelled", "cancelled");

/** Run a streaming method that an `AbortSignal` can stop. */
async function cancellable<T, E extends StreamEvent>(port: SystemPort, method: string, params: Record<string, unknown>, signal: AbortSignal | undefined, onEvent?: (event: E) => void): Promise<T> {
  if (signal?.aborted) throw cancelled();
  let subscription: number | null = null;
  const stop = () => {
    if (subscription !== null) void port.cancel(subscription).catch(() => {});
  };
  signal?.addEventListener("abort", stop, { once: true });
  try {
    return await port.stream<T, E>(method, params, (event) => {
      if (event.type === "started" && "subscriptionId" in event) {
        subscription = event.subscriptionId;
        // Aborted while the call was on its way: cancel as soon as it can be named.
        if (signal?.aborted) stop();
        return;
      }
      onEvent?.(event);
    });
  } catch (e) {
    if (signal?.aborted) throw cancelled();
    throw e;
  } finally {
    signal?.removeEventListener("abort", stop);
  }
}

/** Standard base64 of bytes, in chunks (spreading a large array into `fromCharCode` overflows the stack). */
export function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  const CHUNK = 0x8000;
  for (let i = 0; i < bytes.length; i += CHUNK) binary += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  return btoa(binary);
}

/** `plugin`: see `createAuthApi`. */
export function createExecApi(port: SystemPort, plugin?: string): ExecApi {
  return {
    run(program, args = [], options = {}) {
      const params: Record<string, unknown> = { program, args: [...args] };
      if (plugin) params.plugin = plugin;
      if (options.cwd !== undefined) params.cwd = options.cwd;
      if (options.stdin !== undefined) params.stdin = options.stdin;
      if (options.timeoutMs !== undefined) params.timeoutMs = options.timeoutMs;
      return cancellable<ExecRunResult, StreamEvent>(port, "exec.run", params, options.signal);
    },
  };
}

export function createVfsApi(port: SystemPort): VfsApi {
  const list = (uri: string, options: { cursor?: number; limit?: number } = {}) => port.call<VfsListPage>("vfs.list", { uri, ...options });
  return {
    stat: (uri) => port.call<VfsEntry>("vfs.stat", { uri }),
    list,
    async listAll(uri) {
      const out: VfsEntry[] = [];
      let cursor: number | undefined;
      for (;;) {
        const page = await list(uri, { cursor, limit: 5000 });
        out.push(...page.entries);
        if (page.done || page.next === undefined) return out;
        cursor = page.next;
      }
    },
    read: (uri, options = {}) => port.call<VfsReadResult>("vfs.read", { uri, ...options }),
    async readText(uri) {
      const r = await port.call<VfsReadResult>("vfs.read", { uri, encoding: "utf8" });
      return { text: r.text ?? "", version: r.version, size: r.size };
    },
    write(uri, content, options = {}) {
      const body = typeof content === "string" ? { text: content } : { base64: bytesToBase64(content) };
      return port.call<VfsEntry>("vfs.write", { uri, ...body, ...(options.expectVersion !== undefined ? { expectVersion: options.expectVersion } : {}) });
    },
    diskUsage(uri, options = {}) {
      const params: Record<string, unknown> = { uri };
      if (options.maxDepth !== undefined) params.maxDepth = options.maxDepth;
      if (options.minFraction !== undefined) params.minFraction = options.minFraction;
      return cancellable<DiskUsageResult, DiskUsageEvent>(port, "vfs.diskUsage", params, options.signal, (event) => {
        if (event.type === "progress") options.onProgress?.({ scanned: event.scanned, bytes: event.bytes });
      });
    },
  };
}

/** `plugin` names the acting plugin for hosts that call as the shell (in-realm); a sandbox port binds it itself. */
export function createAuthApi(port: SystemPort, plugin?: string): AuthApi {
  const params = (provider: string) => (plugin ? { provider, plugin } : { provider });
  return {
    authorize: (provider) => port.call("auth.authorize", params(provider)),
    status: (provider) => port.call("auth.status", params(provider)),
    signOut: async (provider) => {
      await port.call("auth.signOut", params(provider));
    },
  };
}
