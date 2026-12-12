// Settings (read once at activation: saving them reloads the plugin) and the
// per-tab state.

import { DEFAULT_CACHE_FOLDERS } from "./insights";

export const PLUGIN = "example.disk-analyzer";

export const SETTING = {
  maxDepth: `${PLUGIN}.maxDepth`,
  chart: `${PLUGIN}.chart`,
  minFraction: `${PLUGIN}.minFraction`,
  cacheFolders: `${PLUGIN}.cacheFolders`,
} as const;

export type ChartKind = "sunburst" | "treemap";

export interface Config {
  maxDepth: number;
  chart: ChartKind;
  minFraction: number;
  cacheFolders: string[];
}

export const DEFAULT_CONFIG: Config = { maxDepth: 6, chart: "sunburst", minFraction: 0.002, cacheFolders: DEFAULT_CACHE_FOLDERS };

/** The kernel caps scans at 32 levels. */
export const MAX_DEPTH_LIMIT = 32;

const isChart = (v: unknown): v is ChartKind => v === "sunburst" || v === "treemap";

export function readConfig(get: (key: string) => unknown): Config {
  const depth = get(SETTING.maxDepth);
  const fraction = get(SETTING.minFraction);
  const chart = get(SETTING.chart);
  const caches = get(SETTING.cacheFolders);
  return {
    maxDepth: typeof depth === "number" && Number.isFinite(depth) ? Math.min(MAX_DEPTH_LIMIT, Math.max(1, Math.round(depth))) : DEFAULT_CONFIG.maxDepth,
    chart: isChart(chart) ? chart : DEFAULT_CONFIG.chart,
    minFraction: typeof fraction === "number" && Number.isFinite(fraction) ? Math.min(0.5, Math.max(0, fraction)) : DEFAULT_CONFIG.minFraction,
    cacheFolders: Array.isArray(caches) ? caches.filter((c): c is string => typeof c === "string" && c.trim() !== "") : DEFAULT_CONFIG.cacheFolders,
  };
}

/** What a tab keeps with the session: its chart type. */
export interface TabState {
  chart?: ChartKind;
}

export function chartOf(state: unknown, fallback: ChartKind): ChartKind {
  const chart = state && typeof state === "object" ? (state as TabState).chart : undefined;
  return isChart(chart) ? chart : fallback;
}

export function withChart(state: unknown, chart: ChartKind): TabState {
  return { ...(state && typeof state === "object" ? (state as TabState) : {}), chart };
}
