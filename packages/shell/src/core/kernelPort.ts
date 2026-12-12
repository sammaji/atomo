// The shell's view of the kernel, as an interface so services can be tested
// without Tauri. `kernel.ts` provides the real one.

import { AtomoError } from "@atomo/sdk";

export interface KernelPort {
  call<T = unknown>(method: string, params?: unknown): Promise<T>;
  stream<T = unknown, E = unknown>(method: string, params: unknown, onEvent: (event: E) => void): Promise<T>;
  /**
   * The kernel as a sandboxed plugin half sees it: calls carry `asPlugin`, so
   * the kernel binds that identity and refuses internal methods.
   */
  forPlugin?(plugin: string): KernelPort;
}

/** Kernel errors arrive as `{ code, message }` objects; make them `AtomoError`s. */
export function toAtomoError(e: unknown): AtomoError {
  if (e instanceof AtomoError) return e;
  if (typeof e === "object" && e !== null && "code" in e) {
    const o = e as { code: unknown; message?: unknown; data?: unknown };
    return new AtomoError(String(o.code), String(o.message ?? o.code), o.data ?? undefined);
  }
  if (e instanceof Error) return new AtomoError("internal", e.message);
  return new AtomoError("internal", String(e));
}

export function errorText(e: unknown): string {
  if (typeof e === "object" && e !== null && "message" in e) return String((e as { message: unknown }).message);
  return String(e);
}

/** True for "this method/command doesn't exist (yet)": degrade gracefully. */
export function isNotFound(e: unknown): boolean {
  const code = toAtomoError(e).code;
  return code === "not_found" || code === "unavailable";
}
