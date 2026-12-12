// The shell's only door to the kernel: four Tauri commands.
//
// The session secret lives in this module's scope, never on `window`, and is
// obtained once at boot, before any plugin frame exists.

import { Channel, invoke } from "@tauri-apps/api/core";
import type { Hello } from "./protocol/generated/Hello";
import type { KernelPort } from "./core/kernelPort";

let secret: string | null = null;
let booting: Promise<Hello> | null = null;

/** Handshake with the kernel. Idempotent per document (React StrictMode mounts twice). */
export function boot(): Promise<Hello> {
  booting ??= invoke<Hello>("kernel_hello").then((hello) => {
    secret = hello.secret;
    return hello;
  });
  return booting;
}

function token(): string {
  if (secret === null) throw new Error("kernel not booted");
  return secret;
}

/**
 * `asPlugin`: relaying for a sandboxed plugin half, whose identity the
 * sandbox bridge bound to its port. The kernel then refuses internal methods
 * and acts as that plugin.
 */
export function call<T>(method: string, params: unknown, asPlugin?: string): Promise<T> {
  return invoke<T>("kernel_call", { method, params, token: token(), asPlugin: asPlugin ?? null });
}

/** Call a streaming method; `onEvent` receives its events in order. */
export function subscribe<T, E>(topic: string, params: unknown, onEvent: (event: E) => void, asPlugin?: string): Promise<T> {
  const channel = new Channel<E>();
  channel.onmessage = onEvent;
  return invoke<T>("kernel_subscribe", { topic, params, channel, token: token(), asPlugin: asPlugin ?? null });
}

/** The hot path: a binary row window (see `protocol/rows.ts`). */
export function listingRows(listingId: number, start: number, end: number): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("listing_rows", { listingId, start, end, token: token() });
}

/** The kernel as the shell's services see it. */
export const kernelPort: KernelPort = {
  call: <T,>(method: string, params?: unknown) => call<T>(method, params ?? {}),
  stream: <T, E>(method: string, params: unknown, onEvent: (e: E) => void) => subscribe<T, E>(method, params, onEvent),
  forPlugin: (plugin: string): KernelPort => ({
    call: <T,>(method: string, params?: unknown) => call<T>(method, params ?? {}, plugin),
    stream: <T, E>(method: string, params: unknown, onEvent: (e: E) => void) => subscribe<T, E>(method, params, onEvent, plugin),
  }),
};
