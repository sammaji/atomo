// React hooks for frontend halves: fine-grained subscriptions through
// useSyncExternalStore with selectors, so a change re-renders only its readers.

import { createContext, useCallback, useContext, useEffect, useRef, useSyncExternalStore, type ReactNode } from "react";
import type { KernelEvent, RegistrySnapshot } from "./protocol";
import type { SelectionState } from "./selection";
import type {
  ContextValue,
  ExecuteOptions,
  FileIconSpec,
  ListingHandle,
  ListingState,
  PaneApi,
  PluginContext,
  SlotItem,
  TabState,
  WorkbenchState,
} from "./types";
import type { CommandInfo } from "./protocol";

const PluginReactContext = createContext<PluginContext | null>(null);

/** The host wraps every contribution it renders in the owning plugin's context. */
export function PluginContextProvider({ ctx, children }: { ctx: PluginContext; children: ReactNode }) {
  return <PluginReactContext.Provider value={ctx}>{children}</PluginReactContext.Provider>;
}

export function usePluginContext(): PluginContext {
  const ctx = useContext(PluginReactContext);
  if (!ctx) throw new Error("usePluginContext: not inside a plugin contribution");
  return ctx;
}

/**
 * useSyncExternalStore with a selector and equality check: re-renders only
 * when the selected slice changes.
 */
export function useStoreSelector<S, T>(
  subscribe: (onChange: () => void) => () => void,
  getSnapshot: () => S,
  selector: (state: S) => T,
  isEqual: (a: T, b: T) => boolean = Object.is,
): T {
  const memo = useRef<{ state: S; selector: (s: S) => T; value: T } | null>(null);
  const get = () => {
    const state = getSnapshot();
    const prev = memo.current;
    if (prev && prev.state === state && prev.selector === selector) return prev.value;
    const value = selector(state);
    const stable = prev && isEqual(prev.value, value) ? prev.value : value;
    memo.current = { state, selector, value: stable };
    return stable;
  };
  return useSyncExternalStore(subscribe, get, get);
}

export function shallowEqual<T>(a: T, b: T): boolean {
  if (Object.is(a, b)) return true;
  if (typeof a !== "object" || typeof b !== "object" || !a || !b) return false;
  if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((v, i) => Object.is(v, b[i]));
  const ka = Object.keys(a);
  const kb = Object.keys(b);
  return ka.length === kb.length && ka.every((k) => Object.is((a as Record<string, unknown>)[k], (b as Record<string, unknown>)[k]));
}

/** A setting's effective value and a setter. */
export function useSetting<T>(key: string, fallback?: T): [T, (value: T | undefined) => Promise<void>] {
  const ctx = usePluginContext();
  const subscribe = useCallback((cb: () => void) => {
    const d = ctx.settings.onDidChange([key], cb);
    return () => d.dispose();
  }, [ctx, key]);
  const value = useSyncExternalStore(subscribe, () => ctx.settings.get<T>(key));
  const set = useCallback((v: T | undefined) => ctx.settings.set(key, v), [ctx, key]);
  return [(value ?? fallback) as T, set];
}

/** One context key. */
export function useContextKey(key: string): ContextValue {
  const ctx = usePluginContext();
  const subscribe = useCallback((cb: () => void) => {
    const d = ctx.context.onDidChange([key], cb);
    return () => d.dispose();
  }, [ctx, key]);
  return useSyncExternalStore(subscribe, () => ctx.context.get(key));
}

/** A when-clause, re-evaluated only when one of its keys changes. Undefined = true. */
export function useWhen(clause: string | undefined): boolean {
  const ctx = usePluginContext();
  const subscribe = useCallback((cb: () => void) => {
    if (!clause) return () => {};
    // Any change may matter for an unparsed clause; the host narrows this to `program.keys`.
    const d = ctx.context.onDidChange(whenKeys(clause), cb);
    return () => d.dispose();
  }, [ctx, clause]);
  return useSyncExternalStore(subscribe, () => ctx.context.evaluate(clause));
}

/** Identifier-like tokens of a clause: a conservative over-approximation of its keys. */
export function whenKeys(clause: string): string[] {
  const out = new Set<string>();
  const stripped = clause.replace(/'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*"/g, " ");
  for (const m of stripped.matchAll(/[A-Za-z_][\w.-]*/g)) {
    const k = m[0];
    if (k !== "true" && k !== "false" && k !== "in") out.add(k);
  }
  return [...out];
}

/** A slice of the workbench model. */
export function useWorkbench<T>(selector: (state: WorkbenchState) => T, isEqual?: (a: T, b: T) => boolean): T {
  const ctx = usePluginContext();
  const subscribe = useCallback((cb: () => void) => {
    const d = ctx.workbench.onDidChange(cb);
    return () => d.dispose();
  }, [ctx]);
  const get = useCallback(() => ctx.workbench.getState(), [ctx]);
  return useStoreSelector(subscribe, get, selector, isEqual);
}

/** The tab in front (re-renders when it changes, not on selection changes elsewhere). */
export function useActiveTab(): TabState | null {
  return useWorkbench((s) => s.tabs.find((t) => t.id === s.activeTabId) ?? null);
}

/** The content area while a location tab is in front, else null. */
export function useActivePane(): PaneApi | null {
  const ctx = usePluginContext();
  // Re-read when another tab comes to the front.
  useWorkbench((s) => s.activeTabId);
  return ctx.workbench.activePane();
}

/** The selection of the active location tab (null while a plugin tab is in front). */
export function useSelection(): SelectionState | null {
  return useWorkbench((s) => {
    const tab = s.tabs.find((t) => t.id === s.activeTabId);
    return tab?.kind === "location" ? tab.selection : null;
  });
}

/** A listing's state (or a slice of it). Rows are read with `listing.getRow` during render. */
export function useListing<T = ListingState>(listing: ListingHandle | null | undefined, selector?: (s: ListingState) => T): T | undefined {
  const subscribe = useCallback((cb: () => void) => (listing ? listing.subscribe(cb) : () => {}), [listing]);
  const get = useCallback(() => listing?.getState(), [listing]);
  return useStoreSelector(subscribe, get, (s) => (s && selector ? selector(s) : (s as T | undefined)), shallowEqual);
}

/** Re-render on every listing change (rows included): for views that draw rows. */
export function useListingVersion(listing: ListingHandle | null | undefined): number {
  const subscribe = useCallback((cb: () => void) => (listing ? listing.subscribe(cb) : () => {}), [listing]);
  return useSyncExternalStore(subscribe, () => listing?.getVersion() ?? 0);
}

export interface CommandHandle {
  info: CommandInfo | undefined;
  enabled: boolean;
  keybinding: string | null;
  run(args?: unknown, options?: ExecuteOptions): Promise<unknown>;
}

/** A command's declaration, live enablement and a runner. */
export function useCommand(id: string): CommandHandle {
  const ctx = usePluginContext();
  const info = ctx.commands.get(id);
  const enabled = useWhen(info?.enablement) && info !== undefined;
  const run = useCallback((args?: unknown, options?: ExecuteOptions) => ctx.commands.execute(id, args, options), [ctx, id]);
  return { info, enabled, keybinding: ctx.commands.keybindingLabel(id), run };
}

/** Subscribe to kernel/plugin events for the component's lifetime. */
export function useEvent(prefixes: readonly string[], listener: (event: KernelEvent) => void): void {
  const ctx = usePluginContext();
  const ref = useRef(listener);
  ref.current = listener;
  const key = prefixes.join("\n");
  useEffect(() => {
    const d = ctx.events.subscribe(key.split("\n"), (e) => ref.current(e));
    return () => d.dispose();
  }, [ctx, key]);
}

/** A slice of the registry snapshot. */
export function useRegistry<T>(selector: (snapshot: RegistrySnapshot) => T, isEqual?: (a: T, b: T) => boolean): T {
  const ctx = usePluginContext();
  const subscribe = useCallback((cb: () => void) => {
    const d = ctx.registry.onDidChange(cb);
    return () => d.dispose();
  }, [ctx]);
  const get = useCallback(() => ctx.registry.snapshot(), [ctx]);
  return useStoreSelector(subscribe, get, selector, isEqual);
}

/** Icon for an entry from the active icon theme (a lookup, no plugin code per row). */
export function useFileIcons(): (name: string, kind: "file" | "directory" | "symlink" | "special") => FileIconSpec {
  const ctx = usePluginContext();
  const subscribe = useCallback((cb: () => void) => {
    const d = ctx.icons.onDidChange(cb);
    return () => d.dispose();
  }, [ctx]);
  // The function identity changes with the theme so memoized rows re-render.
  const version = useSyncExternalStore(subscribe, () => ctx.icons.version());
  // eslint-disable-next-line react-hooks/exhaustive-deps
  return useCallback((name, kind) => ctx.icons.forEntry(name, kind), [ctx, version]);
}

/** Items of a slot, re-read when contributions or `workbench.slots` change. */
export function useSlotItems(slot: string): readonly SlotItem[] {
  const ctx = usePluginContext();
  const subscribe = useCallback((cb: () => void) => {
    const d = ctx.slots.onDidChange(cb);
    return () => d.dispose();
  }, [ctx]);
  return useSyncExternalStore(subscribe, () => ctx.slots.items(slot));
}
