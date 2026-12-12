// The one command service. Palette, menus, keybindings, toolbars and
// views all execute through it with their `source`; it routes to a frontend
// handler (activating its plugin on first use: `onCommand:<id>`) or to the
// kernel, checks enablement, prompts for missing required arguments on user
// gestures, and fills `resources` for gestures: the active selection, or the
// folder the user is in for commands that declare `location:*` access.

import { AtomoError, type CommandHandler, type CommandInfo, type CommandRegistrationOptions, type Disposable, type InvocationSource, type Invocation } from "@atomo/sdk";
import type { ContextKeyService } from "./context";
import type { InvocationTracker } from "./invocations";
import { toAtomoError, type KernelPort } from "./kernelPort";
import type { RegistryStore } from "./registry";

const GESTURES: ReadonlySet<InvocationSource> = new Set(["menu", "keybinding", "palette", "toolbar", "pointer"]);
export const HANDLER_TIMEOUT_MS = 10_000;

export interface ExecuteRequest {
  source: InvocationSource;
  resources?: string[];
  /** Set when a plugin (not the user) executes the command. */
  callerPlugin?: string | null;
  /** Show failures to the user (shell-dispatched gestures); plugins handle their own errors. */
  reportErrors?: boolean;
  /** Backend commands go through this port (a sandboxed caller's `asPlugin` port). */
  kernel?: KernelPort;
}

export interface CommandServiceDeps {
  registry: RegistryStore;
  context: ContextKeyService;
  kernel: KernelPort;
  /** Activate the plugin that owns `commandId` (`onCommand:<id>`). */
  activateFor(commandId: string, plugin: string): Promise<void>;
  /** URIs of the active pane's selection. */
  selection(): Promise<string[]>;
  /** The active location tab's URI (null while a plugin tab is in front). */
  location?(): string | null;
  /** Tracks gesture-run frontend handlers while they run. */
  invocations?: InvocationTracker;
  /** Ask the user for arguments; undefined = cancelled. */
  promptArgs(info: CommandInfo, schema: JsonObjectSchema, partial: Record<string, unknown>): Promise<Record<string, unknown> | undefined>;
  window: string;
  onError?(id: string, error: AtomoError, source: InvocationSource): void;
}

export interface JsonObjectSchema {
  type?: string;
  properties?: Record<string, unknown>;
  required?: string[];
  [k: string]: unknown;
}

interface Registration {
  plugin: string;
  handler: CommandHandler;
  options: CommandRegistrationOptions;
}

export function isGesture(source: InvocationSource): boolean {
  return GESTURES.has(source);
}

/** Required properties `args` lacks (top level). */
export function missingRequired(schema: unknown, args: unknown): string[] {
  if (!schema || typeof schema !== "object") return [];
  const required = (schema as JsonObjectSchema).required;
  if (!Array.isArray(required) || required.length === 0) return [];
  const obj = args && typeof args === "object" ? (args as Record<string, unknown>) : {};
  return required.filter((k) => obj[k] === undefined || obj[k] === null || obj[k] === "");
}

export class CommandService {
  private handlers = new Map<string, Registration>();
  private waiters = new Map<string, Array<() => void>>();

  constructor(private readonly deps: CommandServiceDeps) {}

  /** Bind a frontend handler. Declared commands must be this plugin's `handler: "frontend"` ones. */
  register(plugin: string, id: string, handler: CommandHandler, options: CommandRegistrationOptions = {}): Disposable {
    const info = this.deps.registry.command(id);
    if (info) {
      if (info.plugin !== plugin) throw new AtomoError("forbidden", `${plugin} cannot register ${id}: declared by ${info.plugin}`);
      if (info.half !== "frontend") throw new AtomoError("invalid_params", `${id} is not declared with handler "frontend"`);
    } else if (!id.startsWith(`${plugin}.`)) {
      throw new AtomoError("forbidden", `private command ${id} must be prefixed with ${plugin}.`);
    }
    if (this.handlers.has(id)) throw new AtomoError("alreadyExists", `${id} already has a handler`);
    const reg: Registration = { plugin, handler, options };
    this.handlers.set(id, reg);
    for (const w of this.waiters.get(id) ?? []) w();
    this.waiters.delete(id);
    return {
      dispose: () => {
        if (this.handlers.get(id) === reg) this.handlers.delete(id);
      },
    };
  }

  hasHandler(id: string): boolean {
    return this.handlers.has(id);
  }

  isEnabled(id: string): boolean {
    const info = this.deps.registry.command(id);
    return !!info && this.deps.context.evaluate(info.enablement);
  }

  private waitForHandler(id: string, timeoutMs: number): Promise<Registration> {
    const existing = this.handlers.get(id);
    if (existing) return Promise.resolve(existing);
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        const list = this.waiters.get(id);
        if (list) this.waiters.set(id, list.filter((w) => w !== done));
        reject(new AtomoError("unavailable", `${id}: no handler registered within ${timeoutMs / 1000}s`));
      }, timeoutMs);
      const done = () => {
        clearTimeout(timer);
        resolve(this.handlers.get(id)!);
      };
      let list = this.waiters.get(id);
      if (!list) this.waiters.set(id, (list = []));
      list.push(done);
    });
  }

  async execute<T = unknown>(id: string, args: unknown, req: ExecuteRequest): Promise<T> {
    try {
      return (await this.run(id, args, req)) as T;
    } catch (e) {
      const err = toAtomoError(e);
      if (req.reportErrors) this.deps.onError?.(id, err, req.source);
      throw err;
    }
  }

  private async run(id: string, args: unknown, req: ExecuteRequest): Promise<unknown> {
    const caller = req.callerPlugin ?? null;
    const gesture = caller === null && isGesture(req.source);
    const info = this.deps.registry.command(id);

    if (!info) {
      // Undeclared: private to the plugin that registered it.
      const reg = this.handlers.get(id);
      if (!reg || reg.plugin !== caller) throw new AtomoError("not_found", `no such command: ${id}`);
      return reg.handler(args ?? {}, this.invocation(req, caller, gesture, req.resources ?? []));
    }
    if (!this.deps.context.evaluate(info.enablement)) {
      throw new AtomoError("disabled", `${info.title} is not available here`);
    }

    let finalArgs = args;
    if (caller === null && missingRequired(info.args, args).length > 0) {
      const schema = info.args as JsonObjectSchema;
      const partial = args && typeof args === "object" ? { ...(args as Record<string, unknown>) } : {};
      const prompted = await this.deps.promptArgs(info, schema, partial);
      if (prompted === undefined) return undefined; // cancelled
      finalArgs = prompted;
    }

    if (info.half === "frontend") {
      let reg = this.handlers.get(id);
      if (!reg) {
        const waiting = this.waitForHandler(id, HANDLER_TIMEOUT_MS);
        await this.deps.activateFor(id, info.plugin);
        reg = await waiting;
      }
      const wantsSelection = (reg.options.resources ?? "selection") === "selection";
      const resources = req.resources ?? (gesture ? await this.gestureResources(info, wantsSelection) : []);
      const live = gesture ? this.deps.invocations?.begin(reg.plugin, resources) : undefined;
      try {
        return await reg.handler(finalArgs ?? {}, this.invocation(req, caller, gesture, resources));
      } finally {
        await live?.end();
      }
    }

    const resources = req.resources ?? (gesture ? await this.gestureResources(info, true) : []);
    return (req.kernel ?? this.deps.kernel).call("commands.execute", {
      id,
      args: finalArgs ?? null,
      source: req.source,
      resources,
      window: this.deps.window,
      callerPlugin: caller,
    });
  }

  /**
   * What a gesture hands a command. Location intents mean "the folder you are
   * in", so a command declaring only `location:*` access gets the location; one
   * that also declares other access gets the selection when there is one.
   */
  private async gestureResources(info: CommandInfo, wantsSelection: boolean): Promise<string[]> {
    const access = info.access ?? [];
    const location = access.some((a) => a.startsWith("location:")) ? (this.deps.location?.() ?? null) : null;
    if (!location) return wantsSelection ? this.deps.selection() : [];
    if (wantsSelection && access.some((a) => !a.startsWith("location:"))) {
      const selection = await this.deps.selection();
      if (selection.length > 0) return selection;
    }
    return [location];
  }

  private invocation(req: ExecuteRequest, caller: string | null, gesture: boolean, resources: string[]): Invocation {
    return {
      source: caller ? "plugin" : req.source,
      trustedGesture: gesture,
      caller: caller ?? "user",
      window: this.deps.window,
      resources,
    };
  }
}
