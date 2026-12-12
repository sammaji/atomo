// Menus: computed from the registry at open time with
// precompiled when-clauses, never by plugin code. Items are grouped by
// `group` (`navigation` first, then `N_name` by number, then by name), ordered
// by `order` then title, and attributed to their plugin.
//
// Menu IDs: `resource/context` (items), `location/context` (empty area),
// `tab/context`, `toolbar`, `toolbar/more`, `view/title`, plus any submenu ID
// a contribution names.

import type { MenuItemContribution, MenusContribution } from "@atomo/sdk";
import type { CompiledWhen, ContextKeyService } from "./context";
import type { RegistryStore } from "./registry";

export type BuiltMenuEntry =
  | {
      kind: "command";
      key: string;
      command: string;
      title: string;
      icon?: string;
      enabled: boolean;
      shortcut: string | null;
      plugin: string;
      attribution: string;
      args?: unknown;
    }
  | { kind: "submenu"; key: string; title: string; icon?: string; plugin: string; attribution: string; items: BuiltMenuEntry[] }
  | { kind: "separator"; key: string };

interface Prepared {
  plugin: string;
  item: MenuItemContribution;
  group: string;
  when: CompiledWhen;
  enablement: CompiledWhen;
  title: string;
}

export function compareGroups(a: string, b: string): number {
  if (a === b) return 0;
  if (a === "navigation") return -1;
  if (b === "navigation") return 1;
  if (a === "") return 1; // ungrouped last
  if (b === "") return -1;
  const na = /^(\d+)_/.exec(a);
  const nb = /^(\d+)_/.exec(b);
  if (na && nb && na[1] !== nb[1]) return Number(na[1]) - Number(nb[1]);
  if (na && !nb) return -1;
  if (!na && nb) return 1;
  return a < b ? -1 : 1;
}

export class MenuService {
  private cacheHash = "";
  private cache = new Map<string, Prepared[]>();

  constructor(
    private readonly registry: RegistryStore,
    private readonly context: ContextKeyService,
    private readonly shortcut: (command: string) => string | null,
  ) {}

  /** Contributions to one menu, sorted, with compiled clauses (cached per registry). */
  prepared(menuId: string): Prepared[] {
    if (this.cacheHash !== this.registry.hash) {
      this.cache.clear();
      this.cacheHash = this.registry.hash;
    }
    let list = this.cache.get(menuId);
    if (list) return list;
    list = [];
    for (const c of this.registry.contributions<MenusContribution>("atomo.workbench/menus")) {
      const items = c.value?.[menuId];
      if (!Array.isArray(items)) continue;
      for (const item of items) {
        if (!item || (typeof item.command !== "string" && typeof item.submenu !== "string")) continue;
        const info = item.command ? this.registry.command(item.command) : undefined;
        if (item.command && !info) continue; // command not declared (yet): skip
        list.push({
          plugin: c.plugin,
          item,
          group: item.group ?? "",
          when: this.context.compile(item.when),
          enablement: this.context.compile(info?.enablement),
          title: item.title ?? info?.title ?? item.submenu ?? "",
        });
      }
    }
    list.sort(
      (a, b) =>
        compareGroups(a.group, b.group) ||
        (a.item.order ?? Number.MAX_SAFE_INTEGER) - (b.item.order ?? Number.MAX_SAFE_INTEGER) ||
        a.title.localeCompare(b.title),
    );
    this.cache.set(menuId, list);
    return list;
  }

  /** Evaluate a menu now: visible items, enablement, separators between groups. */
  build(menuId: string, depth = 0): BuiltMenuEntry[] {
    const list = this.prepared(menuId);
    if (list.length === 0) return [];
    const visible = this.context.evaluateMany(list.map((p) => p.when));
    const enabled = this.context.evaluateMany(list.map((p) => p.enablement));
    const out: BuiltMenuEntry[] = [];
    let lastGroup: string | null = null;
    list.forEach((p, i) => {
      if (!visible[i]) return;
      let entry: BuiltMenuEntry | null;
      const attribution = this.registry.displayName(p.plugin);
      if (p.item.submenu) {
        const items = depth < 3 ? this.build(p.item.submenu, depth + 1) : [];
        entry = items.length ? { kind: "submenu", key: `${menuId}:${i}`, title: p.title, icon: p.item.icon, plugin: p.plugin, attribution, items } : null;
      } else {
        const command = p.item.command!;
        entry = {
          kind: "command",
          key: `${menuId}:${i}`,
          command,
          title: p.title,
          icon: p.item.icon ?? this.registry.command(command)?.icon,
          enabled: enabled[i] ?? true,
          shortcut: this.shortcut(command),
          plugin: p.plugin,
          attribution,
          args: p.item.args,
        };
      }
      if (!entry) return;
      if (lastGroup !== null && p.group !== lastGroup) out.push({ kind: "separator", key: `${menuId}:sep${i}` });
      lastGroup = p.group;
      out.push(entry);
    });
    return out;
  }
}
