// `@atomo/sdk/sandbox`: the SDK as a sandboxed frontend half sees it. A
// sandbox bundle aliases `@atomo/sdk` here, so plugin source is the
// same as in-realm: everything is re-exported, and `definePlugin` also hands
// the module to the worker loader, which starts it on the host's port.

import type { PluginModule } from "../types";
import { REGISTER_KEY, type SandboxInit } from "./protocol";
import { startSandbox } from "./runtime";

export * from "../index";
export { createPortTransport, type PortTransport } from "./transport";
export { SandboxChannel } from "./channel";
export { startSandbox } from "./runtime";
export * from "./protocol";

type Register = (start: (port: MessagePort, init: SandboxInit) => void) => void;

/** Brands a frontend half and, inside a sandbox worker, registers it with the loader. */
export function definePlugin(module: PluginModule): PluginModule {
  const register = (globalThis as Record<symbol, unknown>)[REGISTER_KEY] as Register | undefined;
  if (typeof register === "function") register((port, init) => startSandbox(module, port, init));
  return module;
}
