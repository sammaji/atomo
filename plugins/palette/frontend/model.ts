// Palette model: provider routing and result merging. Pure (tested).

import { fuzzyBest, type FuzzyMatch, type PaletteProviderContribution } from "@atomo/sdk";

export interface PaletteItem {
  id: string;
  label: string;
  /** Secondary text after the label (path, category). */
  description?: string;
  icon?: string;
  /** A design token or CSS color for the icon. */
  iconColor?: string;
  /** Pre-formatted keybinding label. */
  shortcut?: string | null;
  /** Contributing plugin's display name. */
  attribution?: string;
  disabled?: boolean;
  /** Shown regardless of the query (e.g. "Go to /typed/path"). */
  alwaysShow?: boolean;
  /** Higher sorts first when the query is empty (MRU, recency). */
  boost?: number;
  run(): void | Promise<void>;
}

export interface PaletteProvider {
  provide(query: string, signal: AbortSignal): Promise<PaletteItem[]> | PaletteItem[];
}

export interface Route {
  /** Providers to run, all with `query`. */
  providers: PaletteProviderContribution[];
  query: string;
  /** The provider whose prefix matched (null: default routing). */
  active: PaletteProviderContribution | null;
}

/** Longest matching non-empty prefix wins; otherwise the empty-prefix providers plus the default (`>`). */
export function route(input: string, providers: readonly PaletteProviderContribution[], defaultPrefix = ">"): Route {
  let best: PaletteProviderContribution | null = null;
  for (const p of providers) {
    if (p.prefix && input.startsWith(p.prefix) && (!best || p.prefix.length > best.prefix.length)) best = p;
  }
  if (best) return { providers: [best], query: input.slice(best.prefix.length).trimStart(), active: best };
  const fallback = providers.filter((p) => p.prefix === "" || p.prefix === defaultPrefix);
  return { providers: fallback, query: input.trim(), active: null };
}

export interface Ranked {
  item: PaletteItem;
  match: FuzzyMatch | null;
  score: number;
}

/** Score and order items for a query; empty query keeps provider order with boosts first. */
export function rank(items: readonly PaletteItem[], query: string, limit = 200): Ranked[] {
  const out: Ranked[] = [];
  const q = query.trim();
  items.forEach((item, i) => {
    if (!q) {
      out.push({ item, match: null, score: (item.boost ?? 0) * 1000 - i * 0.001 });
      return;
    }
    const m = fuzzyBest(q, [item.label, item.description]);
    if (m) out.push({ item, match: m, score: m.score + (item.boost ?? 0) * 0.5 + (item.alwaysShow ? 1000 : 0) });
    else if (item.alwaysShow) out.push({ item, match: null, score: 1000 });
  });
  out.sort((a, b) => b.score - a.score);
  return out.slice(0, limit);
}

/** Split a label into plain and highlighted runs by matched positions. */
export function highlight(label: string, positions: readonly number[]): Array<{ text: string; hit: boolean }> {
  if (positions.length === 0) return [{ text: label, hit: false }];
  const hits = new Set(positions);
  const runs: Array<{ text: string; hit: boolean }> = [];
  for (let i = 0; i < label.length; i++) {
    const hit = hits.has(i);
    const last = runs[runs.length - 1];
    if (last && last.hit === hit) last.text += label[i];
    else runs.push({ text: label[i]!, hit });
  }
  return runs;
}

/** Most-recently-used list: `id` to the front, deduplicated, capped. */
export function pushRecent<T>(list: readonly T[], value: T, cap: number, same: (a: T, b: T) => boolean = Object.is): T[] {
  return [value, ...list.filter((x) => !same(x, value))].slice(0, Math.max(0, cap));
}
