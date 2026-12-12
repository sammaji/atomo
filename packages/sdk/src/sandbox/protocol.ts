// The wire protocol between a sandboxed frontend half (a dedicated worker)
// and the shell's host bridge, over one `MessagePort` the host creates.
// The port *is* the identity: nothing here names the plugin.
//
// Functions never cross the port. They are replaced by handles
// (`{ [FN]: id }`) on the sandbox side; the host turns handles into stubs
// that `invoke` the original asynchronously (event handlers, data sources,
// notification actions). The host releases handles it no longer holds.

import type { ContextValue, Env, PluginMeta, WorkbenchState } from "../types";
import type { KernelEvent, RegistrySnapshot } from "../protocol";

/** Bumped on incompatible changes; the host refuses other versions. */
export const SANDBOX_PROTOCOL = 1;

/** Installed by the worker loader; the sandbox `definePlugin` hands it the plugin's start function. */
export const REGISTER_KEY = Symbol.for("atomo.sandbox.register");

/** Key of a function handle. */
export const FN = "__atomoFn";

export interface FnHandle {
  [FN]: number;
}

export interface WireError {
  code: string;
  message: string;
}

/** Everything the sandbox needs at start; later changes arrive as `push` messages. */
export interface SandboxInit {
  protocol: number;
  plugin: PluginMeta;
  env: Env;
  registry: RegistrySnapshot;
  /** Only the settings this plugin may read (own + public). */
  settings: Record<string, unknown>;
  context: Record<string, ContextValue>;
  workbench: WorkbenchState;
  strings?: Record<string, string>;
}

/** Calls the host makes into the sandbox. */
export type HostCallOp = "activate" | "deactivate" | "command.invoke" | "view.mount" | "view.update" | "view.unmount";

export type PushMessage =
  | { t: "push"; kind: "settings"; changes: Array<[string, unknown]> }
  | { t: "push"; kind: "context"; changes: Record<string, ContextValue | null> }
  | { t: "push"; kind: "workbench"; state: WorkbenchState }
  | { t: "push"; kind: "registry"; snapshot: RegistrySnapshot }
  | { t: "push"; kind: "when"; clause: string; value: boolean }
  | { t: "push"; kind: "event"; sub: number; event: KernelEvent };

export type HostToSandbox =
  | { t: "res"; id: number; ok: true; value?: unknown }
  | { t: "res"; id: number; ok: false; error: WireError }
  | { t: "call"; id: number; op: HostCallOp; params?: unknown }
  | { t: "invoke"; fn: number; args: unknown[]; call?: number }
  /** `seq`: the last sandbox message the host had seen; handles re-sent after it stay alive. */
  | { t: "release"; fns: number[]; seq: number }
  | { t: "ping"; n: number }
  | PushMessage;

export type SandboxToHost =
  | { t: "req"; id: number; op: string; params?: unknown }
  | { t: "callResult"; id: number; ok: true; value?: unknown }
  | { t: "callResult"; id: number; ok: false; error: WireError }
  | { t: "invokeResult"; call: number; ok: true; value?: unknown }
  | { t: "invokeResult"; call: number; ok: false; error: WireError }
  | { t: "mutate"; root: number; records: unknown[] }
  | { t: "viewError"; root: number; error: WireError }
  | { t: "pong"; n: number }
  | { t: "hello"; protocol: number };

export function isFnHandle(v: unknown): v is FnHandle {
  return typeof v === "object" && v !== null && typeof (v as Record<string, unknown>)[FN] === "number" && Object.keys(v).length === 1;
}

const MAX_DEPTH = 32;

/**
 * Plain data for the port: functions become handles, class instances become
 * their own enumerable data, anything unclonable is dropped. `fn` registers a
 * function and returns its handle ID; without it, functions are dropped.
 */
export function encodeValue(value: unknown, fn?: (f: (...args: unknown[]) => unknown) => number, depth = 0): unknown {
  if (value === null || value === undefined) return value;
  const type = typeof value;
  if (type === "string" || type === "number" || type === "boolean" || type === "bigint") return value;
  if (type === "function") return fn ? { [FN]: fn(value as (...args: unknown[]) => unknown) } : undefined;
  if (type !== "object" || depth > MAX_DEPTH) return undefined;
  if (Array.isArray(value)) return value.map((v) => encodeValue(v, fn, depth + 1));
  if (value instanceof Date) return new Date(value.getTime());
  if (value instanceof Set) return new Set([...value].map((v) => encodeValue(v, fn, depth + 1)));
  if (value instanceof Map) return new Map([...value].map(([k, v]) => [encodeValue(k, fn, depth + 1), encodeValue(v, fn, depth + 1)]));
  if (ArrayBuffer.isView(value) || value instanceof ArrayBuffer) return value;
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(value)) {
    if (key === "__proto__") continue;
    const v = encodeValue((value as Record<string, unknown>)[key], fn, depth + 1);
    if (v !== undefined) out[key] = v;
  }
  return out;
}

/** The inverse on the receiving side: handles become `stub(id)`. Never trusts prototypes. */
export function decodeValue(value: unknown, stub?: (id: number) => unknown, depth = 0): unknown {
  if (value === null || typeof value !== "object") return value;
  if (depth > MAX_DEPTH) return undefined;
  if (isFnHandle(value)) return stub ? stub(value[FN]) : undefined;
  if (Array.isArray(value)) return value.map((v) => decodeValue(v, stub, depth + 1));
  if (value instanceof Set) return new Set([...value].map((v) => decodeValue(v, stub, depth + 1)));
  if (value instanceof Map) return new Map([...value].map(([k, v]) => [decodeValue(k, stub, depth + 1), decodeValue(v, stub, depth + 1)]));
  if (value instanceof Date || ArrayBuffer.isView(value) || value instanceof ArrayBuffer) return value;
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(value)) {
    if (key === "__proto__") continue;
    out[key] = decodeValue((value as Record<string, unknown>)[key], stub, depth + 1);
  }
  return out;
}

/** An error for the wire (stable `code`). */
export function toWireError(e: unknown): WireError {
  if (typeof e === "object" && e !== null && "code" in e) {
    const o = e as { code: unknown; message?: unknown };
    return { code: String(o.code), message: String(o.message ?? o.code) };
  }
  if (e instanceof Error) return { code: "internal", message: e.message };
  return { code: "internal", message: String(e) };
}
