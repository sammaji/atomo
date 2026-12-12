// `definePlugin` and the transport seam.
//
// The host builds a `PluginTransport` per plugin instance with the plugin's
// identity bound in (in-realm: direct calls into the shell; sandboxed: a
// MessagePort RPC client). `createPluginContext` adds the pieces that run
// on the plugin's side of the boundary: logging, l10n and the ledger.

import type { Disposable, L10nApi, Logger, PluginContext, PluginModule } from "./types";

/** Brands a frontend half. `export default definePlugin({ activate(ctx) { … } })`. */
export function definePlugin(module: PluginModule): PluginModule {
  return module;
}

/** Everything a host supplies; the plugin-side sugar is added by `createPluginContext`. */
export type PluginTransport = Omit<PluginContext, "log" | "l10n" | "track"> & {
  /** Record a disposable in the host's per-plugin ledger. */
  track<T extends Disposable>(disposable: T): T;
  /** The plugin's l10n bundle (`%key%` → string), if any. */
  strings?: Readonly<Record<string, string>>;
};

export function createPluginContext(transport: PluginTransport): PluginContext {
  const id = transport.plugin.id;
  const tag = `[${id}]`;
  const log: Logger = {
    debug: (...a) => console.debug(tag, ...a),
    info: (...a) => console.info(tag, ...a),
    warn: (...a) => console.warn(tag, ...a),
    error: (...a) => console.error(tag, ...a),
  };
  const strings = transport.strings ?? {};
  const l10n: L10nApi = { t: (key, args) => translate(strings, key, args) };
  const { strings: _strings, ...rest } = transport;
  return { ...rest, log, l10n };
}

/** `%key%` / `key` → bundle string or the key itself, with `{name}` interpolation. */
export function translate(strings: Readonly<Record<string, string>>, key: string, args?: Record<string, string | number>): string {
  const bare = /^%(.+)%$/.exec(key)?.[1] ?? key;
  const text = strings[bare] ?? bare;
  if (!args) return text;
  return text.replace(/\{(\w+)\}/g, (m, name: string) => (name in args ? String(args[name]) : m));
}

/** A Disposable from a function; idempotent. */
export function toDisposable(fn: () => void): Disposable {
  let done = false;
  return {
    dispose() {
      if (done) return;
      done = true;
      fn();
    },
  };
}

/** Dispose many in reverse order, isolating failures. */
export function disposeAll(items: Iterable<Disposable>): void {
  for (const d of [...items].reverse()) {
    try {
      d.dispose();
    } catch (e) {
      console.error("[atomo] dispose failed", e);
    }
  }
}
