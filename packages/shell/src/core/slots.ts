// Slot contents: every contribution that renders into a named slot,
// in effective order. Users hide, move and reorder contributions through the
// `workbench.slots` setting without code:
//
//   "workbench.slots": {
//     "sidebar.primary": { "order": ["atomo.places.favorites", "acme.cloud"], "hidden": ["atomo.places.benchmarks"] },
//     "inspector":       { "order": ["atomo.preview"] }
//   }
//
// Entries match a contribution ID or a whole plugin ID. Listing a
// contribution ID in another slot's `order` moves it there (a plugin ID only
// orders that plugin's items within their own slot).

import type {
  Disposable,
  SidebarSectionContribution,
  SlotItem,
  StatusBarItemContribution,
  ToolbarItemContribution,
  ViewContribution,
} from "@atomo/sdk";
import { Emitter } from "./emitter";
import type { RegistryStore } from "./registry";
import type { SettingsStore } from "./settings";

export type SlotsSetting = Record<string, { order?: string[]; hidden?: string[] } | undefined>;

interface Candidate {
  item: SlotItem;
  slot: string;
  /** Default ordering key within the declared slot. */
  rank: [number, number, string];
}

function asRecord(v: unknown): Record<string, unknown> {
  return v && typeof v === "object" ? (v as Record<string, unknown>) : {};
}

/** All slot candidates from the registry, with their declared slot and default rank. */
export function collectCandidates(registry: RegistryStore): Candidate[] {
  const out: Candidate[] = [];
  const ord = (n: number | undefined) => (typeof n === "number" ? n : 1000);
  for (const { plugin, value: v } of registry.items<ViewContribution>("atomo.workbench/views")) {
    if (!v?.id || !v.slot) continue;
    out.push({
      slot: v.slot,
      rank: [0, ord(v.order), v.title ?? v.id],
      item: { id: v.id, plugin, kind: "view", title: v.title ?? v.id, icon: v.icon, when: v.when, component: true, value: asRecord(v) },
    });
  }
  for (const { plugin, value: v } of registry.items<SidebarSectionContribution>("atomo.workbench/sidebarSections")) {
    if (!v?.id) continue;
    out.push({
      slot: "sidebar.primary",
      rank: [0, ord(v.order), v.title ?? v.id],
      item: { id: v.id, plugin, kind: "sidebarSection", title: v.title ?? v.id, when: v.when, component: !!v.component, value: asRecord(v) },
    });
  }
  for (const { plugin, value: v } of registry.items<ToolbarItemContribution>("atomo.workbench/toolbarItems")) {
    if (!v?.id) continue;
    const group = v.group ?? "";
    const groupRank = group === "navigation" ? 0 : group === "location" ? 1 : group === "view" ? 2 : group === "search" ? 4 : 3;
    out.push({
      slot: "toolbar",
      rank: [groupRank, ord(v.order), v.id],
      item: { id: v.id, plugin, kind: "toolbarItem", title: v.title ?? v.id, icon: v.icon, when: v.when, component: !!v.component, value: asRecord(v) },
    });
  }
  for (const { plugin, value: v } of registry.items<StatusBarItemContribution>("atomo.workbench/statusBarItems")) {
    if (!v?.id) continue;
    // Left items: high priority first (leftmost); right items: high priority last (rightmost).
    const p = typeof v.priority === "number" ? v.priority : 0;
    out.push({
      slot: "statusbar",
      rank: [v.alignment === "right" ? 1 : 0, v.alignment === "right" ? p : -p, v.id],
      item: { id: v.id, plugin, kind: "statusBarItem", title: v.tooltip ?? v.text ?? v.id, when: v.when, component: !!v.component, value: asRecord(v) },
    });
  }
  return out;
}

function matches(item: SlotItem, ref: string): boolean {
  return item.id === ref || item.plugin === ref;
}

/** Effective items of `slot` given the user's `workbench.slots` overrides. Pure. */
export function slotItems(candidates: readonly Candidate[], slot: string, setting: SlotsSetting | undefined): SlotItem[] {
  const cfg = setting ?? {};
  const effectiveSlot = (c: Candidate): string => {
    for (const [name, s] of Object.entries(cfg)) {
      if (name !== c.slot && s?.order?.includes(c.item.id)) return name;
    }
    return c.slot;
  };
  const here = candidates.filter((c) => effectiveSlot(c) === slot);
  const hidden = cfg[slot]?.hidden ?? [];
  const visible = here.filter((c) => !hidden.some((ref) => matches(c.item, ref)));
  const order = cfg[slot]?.order ?? [];
  const pos = (c: Candidate) => {
    const i = order.findIndex((ref) => matches(c.item, ref));
    return i < 0 ? Number.MAX_SAFE_INTEGER : i;
  };
  visible.sort((a, b) => pos(a) - pos(b) || a.rank[0] - b.rank[0] || a.rank[1] - b.rank[1] || a.rank[2].localeCompare(b.rank[2]));
  return visible.map((c) => c.item);
}

/** Cached slot contents; arrays are stable until the registry or `workbench.slots` changes. */
export class SlotService {
  private candidates: Candidate[] = [];
  private cache = new Map<string, readonly SlotItem[]>();
  private changed = new Emitter<void>();

  constructor(
    private readonly registry: RegistryStore,
    private readonly settings: SettingsStore,
  ) {
    this.refresh();
    registry.onDidChange(() => this.refresh(true));
    settings.onDidChange(["workbench.slots"], () => this.refresh(true));
  }

  private refresh(notify = false) {
    this.candidates = collectCandidates(this.registry);
    this.cache.clear();
    if (notify) this.changed.emit();
  }

  items(slot: string): readonly SlotItem[] {
    let list = this.cache.get(slot);
    if (!list) {
      list = slotItems(this.candidates, slot, this.settings.get<SlotsSetting>("workbench.slots"));
      this.cache.set(slot, list);
    }
    return list;
  }

  /** Find an item by contribution ID in any slot. */
  find(id: string): SlotItem | undefined {
    return this.candidates.find((c) => c.item.id === id)?.item;
  }

  onDidChange(listener: () => void): Disposable {
    return this.changed.on(listener);
  }
}
