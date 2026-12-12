// The sidebar's Extensions group: rows that plugins contribute to
// `atomo.workbench/sidebarItems`, and a row for every plugin that is waiting
// for the user to review its permissions.

import type { PluginContext, PluginInfo, RegistrySnapshot, SidebarItemContribution } from "@atomo/sdk";

export const SIDEBAR_ITEMS = "atomo.workbench/sidebarItems";
const PROVIDERS = "atomo.vfs/providers";
const MAX_DEPTH = 4;

export interface ExtensionRow {
  /** Unique across the group: `<plugin>/<id>/<child id>…`. */
  key: string;
  plugin: string;
  pluginName: string;
  item: SidebarItemContribution;
  children: ExtensionRow[];
}

function isItem(v: unknown): v is SidebarItemContribution {
  const o = v as Partial<SidebarItemContribution> | null;
  return !!o && typeof o === "object" && typeof o.id === "string" && o.id.length > 0 && typeof o.title === "string";
}

/** Declared order (`order`, then as listed); items without `order` keep their place after ordered ones. */
function ordered(items: readonly SidebarItemContribution[]): SidebarItemContribution[] {
  return items
    .map((item, index) => ({ item, index }))
    .sort((a, b) => (a.item.order ?? 1000) - (b.item.order ?? 1000) || a.index - b.index)
    .map((x) => x.item);
}

function toRows(items: readonly unknown[], plugin: string, pluginName: string, parent: string, depth: number): ExtensionRow[] {
  if (depth > MAX_DEPTH) return [];
  return ordered(items.filter(isItem)).map((item) => {
    const key = `${parent}/${item.id}`;
    return { key, plugin, pluginName, item, children: toRows(Array.isArray(item.children) ? item.children : [], plugin, pluginName, key, depth + 1) };
  });
}

/** Contributed rows of every enabled plugin, top level sorted by `order`, then title. */
export function extensionRows(snapshot: RegistrySnapshot): ExtensionRow[] {
  const names = new Map(snapshot.plugins.map((p) => [p.id, p.displayName || p.id]));
  const rows: ExtensionRow[] = [];
  for (const { plugin, value } of snapshot.contributions[SIDEBAR_ITEMS] ?? []) {
    if (!Array.isArray(value)) continue;
    rows.push(...toRows(value, plugin, names.get(plugin) ?? plugin, plugin, 0));
  }
  return rows.sort((a, b) => (a.item.order ?? 1000) - (b.item.order ?? 1000) || a.item.title.localeCompare(b.item.title));
}

/** Plugins held until the user reviews their permissions. */
export function pendingApproval(snapshot: RegistrySnapshot): PluginInfo[] {
  return snapshot.plugins.filter((p) => p.needsConsent).sort((a, b) => (a.displayName || a.id).localeCompare(b.displayName || b.id));
}

function schemeOf(uri: string): string | null {
  const m = /^([a-z][a-z0-9+.-]*):/i.exec(uri);
  return m ? m[1]!.toLowerCase() : null;
}

function uriSchemes(items: readonly unknown[], out: Set<string>, depth = 0): void {
  if (depth > MAX_DEPTH) return;
  for (const item of items.filter(isItem)) {
    const scheme = item.uri ? schemeOf(item.uri) : null;
    if (scheme) out.add(scheme);
    if (Array.isArray(item.children)) uriSchemes(item.children, out, depth + 1);
  }
}

/**
 * Provider schemes a plugin already lists under Extensions (a row of its own
 * that opens a URI of that scheme): Locations leaves them out, so they don't
 * appear twice. Only the provider's own plugin can do this.
 */
export function schemesListedByOwner(snapshot: RegistrySnapshot): Set<string> {
  const listed = new Map<string, Set<string>>();
  for (const { plugin, value } of snapshot.contributions[SIDEBAR_ITEMS] ?? []) {
    if (!Array.isArray(value)) continue;
    const set = listed.get(plugin) ?? new Set<string>();
    uriSchemes(value, set);
    listed.set(plugin, set);
  }
  const hidden = new Set<string>();
  for (const { plugin, value } of snapshot.contributions[PROVIDERS] ?? []) {
    for (const p of Array.isArray(value) ? value : []) {
      const scheme = (p as { scheme?: unknown } | null)?.scheme;
      if (typeof scheme === "string" && listed.get(plugin)?.has(scheme.toLowerCase())) hidden.add(scheme);
    }
  }
  return hidden;
}

/**
 * The resources a row hands its command: the folder the user is in, or the
 * home folder. Undefined lets the command service decide, as for any click.
 */
export function rowResources(item: SidebarItemContribution, location: string | null, homeUri: string): string[] | undefined {
  switch (item.resource) {
    case "location":
      return location ? [location] : [];
    case "home":
      return [homeUri];
    default:
      return undefined;
  }
}

/** What a row does, in words, for its tooltip. */
export function rowTooltip(row: ExtensionRow, commandTitle: string | undefined, homeLabel = "your home folder"): string {
  const { item } = row;
  const what = item.tooltip ?? (item.uri ? `Open ${item.uri}` : commandTitle ? (item.resource === "home" ? `${commandTitle} on ${homeLabel}` : item.resource === "location" ? `${commandTitle} on the folder you are in` : commandTitle) : item.title);
  return `${what}\nFrom ${row.pluginName}`;
}

type Listener = () => void;

/** Which rows are expanded, remembered across sessions. */
export class ExpandedRows {
  private open = new Set<string>();
  private snapshot: ReadonlySet<string> = new Set();
  private listeners = new Set<Listener>();

  constructor(private readonly ctx: Pick<PluginContext, "storage" | "log">) {}

  async load(): Promise<void> {
    const stored = await this.ctx.storage.get<unknown>("extensions.expanded").catch(() => undefined);
    if (Array.isArray(stored)) this.open = new Set(stored.filter((k): k is string => typeof k === "string"));
    this.emit();
  }

  subscribe = (l: Listener): (() => void) => {
    this.listeners.add(l);
    return () => this.listeners.delete(l);
  };

  get = (): ReadonlySet<string> => this.snapshot;

  toggle(key: string, expanded = !this.open.has(key)): void {
    if (expanded === this.open.has(key)) return;
    if (expanded) this.open.add(key);
    else this.open.delete(key);
    this.emit();
    void this.ctx.storage.set("extensions.expanded", [...this.open]).catch((e) => this.ctx.log.warn("could not save the expanded rows", e));
  }

  private emit() {
    this.snapshot = new Set(this.open);
    for (const l of this.listeners) l();
  }
}
