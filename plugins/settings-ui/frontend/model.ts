// The settings editor's model: pages of setting schemas from the registry,
// staged edits, and the errors a save can come back with. Pure, so it can be
// tested without a shell.

import type { RegistrySnapshot } from "@atomo/sdk";
import type { JsonSchema } from "@atomo/ui";

export interface SettingEntry {
  key: string;
  plugin: string;
  schema: JsonSchema;
  default: unknown;
}

export interface SettingsPage {
  /** `general`, or the ID of the plugin whose settings the page shows. */
  id: string;
  title: string;
  description?: string;
  /** Plugins whose settings appear on the page. */
  plugins: string[];
  entries: SettingEntry[];
}

export const GENERAL_PAGE = "general";
/** Window-wide settings shown on the General page rather than under their plugin. */
const GENERAL_PLUGINS = ["atomo.workbench", "atomo.theming"];

export function settingEntries(snapshot: RegistrySnapshot): SettingEntry[] {
  return Object.entries(snapshot.settings)
    .map(([key, info]) => ({ key, plugin: info.plugin, schema: (info.schema && typeof info.schema === "object" ? info.schema : {}) as JsonSchema, default: info.default }))
    .sort((a, b) => a.key.localeCompare(b.key));
}

/** General first, then one page per plugin that declares settings, by title. */
export function settingsPages(snapshot: RegistrySnapshot): SettingsPage[] {
  const plugins = new Map(snapshot.plugins.map((p) => [p.id, p]));
  const byPlugin = new Map<string, SettingEntry[]>();
  for (const e of settingEntries(snapshot)) {
    const list = byPlugin.get(e.plugin) ?? [];
    list.push(e);
    byPlugin.set(e.plugin, list);
  }
  const general: SettingsPage = {
    id: GENERAL_PAGE,
    title: "General",
    description: "Window, files and appearance.",
    plugins: GENERAL_PLUGINS.filter((p) => byPlugin.has(p)),
    entries: GENERAL_PLUGINS.flatMap((p) => byPlugin.get(p) ?? []),
  };
  const others = [...byPlugin.entries()]
    .filter(([plugin]) => !GENERAL_PLUGINS.includes(plugin))
    .map(([plugin, entries]): SettingsPage => {
      const info = plugins.get(plugin);
      return { id: plugin, title: info?.displayName || plugin, description: info?.description || undefined, plugins: [plugin], entries };
    })
    .sort((a, b) => a.title.localeCompare(b.title));
  return general.entries.length ? [general, ...others] : others;
}

export function matchesSetting(e: SettingEntry, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  const hay = [e.key, e.schema.title, e.schema.description, e.schema.markdownDescription].filter((s): s is string => typeof s === "string").join(" ").toLowerCase();
  return q.split(/\s+/).every((w) => hay.includes(w));
}

/** Settings whose schema the form can't edit directly get a JSON editor. */
export function needsJsonEditor(schema: JsonSchema): boolean {
  if (schema.enum) return false;
  const t = Array.isArray(schema.type) ? schema.type[0] : schema.type;
  if (t === "object") return !schema.properties || Object.keys(schema.properties).length === 0;
  if (t === "array") {
    const items = schema.items;
    return !items || items.type !== "string";
  }
  return t === undefined;
}

export function sameValue(a: unknown, b: unknown): boolean {
  return JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
}

export function isModified(value: unknown, def: unknown): boolean {
  return !sameValue(value, def);
}

/** Staged edits: key → new value, or null to reset it to its default. */
export type Draft = Readonly<Record<string, unknown>>;

/** What a field shows: the staged value, else the saved one, else the default. */
export function shownValue(entry: SettingEntry, saved: unknown, draft: Draft): unknown {
  if (Object.prototype.hasOwnProperty.call(draft, entry.key)) {
    const staged = draft[entry.key];
    return staged === null ? entry.default : staged;
  }
  return saved ?? entry.default;
}

/** Stage `value` for `entry`; staging what is already saved drops the edit. */
export function stage(draft: Draft, entry: SettingEntry, value: unknown, saved: unknown): Draft {
  const { [entry.key]: _old, ...rest } = draft;
  const effectiveSaved = saved ?? entry.default;
  if (value === undefined) return saved === undefined ? rest : { ...rest, [entry.key]: null };
  if (sameValue(value, effectiveSaved)) return rest;
  // Back to the default: store nothing rather than a copy of the default.
  if (sameValue(value, entry.default)) return { ...rest, [entry.key]: null };
  return { ...rest, [entry.key]: value };
}

/** Stage a reset of every entry that differs from its default. */
export function stageDefaults(entries: readonly SettingEntry[], saved: (key: string) => unknown): Draft {
  const out: Record<string, unknown> = {};
  for (const e of entries) if (saved(e.key) !== undefined && isModified(saved(e.key), e.default)) out[e.key] = null;
  return out;
}

/** Staged values grouped by the plugin that owns them (one `settings.save` each). */
export function valuesByPlugin(entries: readonly SettingEntry[], draft: Draft): Map<string, Record<string, unknown>> {
  const owner = new Map(entries.map((e) => [e.key, e.plugin]));
  const out = new Map<string, Record<string, unknown>>();
  for (const [key, value] of Object.entries(draft)) {
    const plugin = owner.get(key);
    if (!plugin) continue;
    const values = out.get(plugin) ?? {};
    values[key] = value ?? null;
    out.set(plugin, values);
  }
  return out;
}

/** Per-setting messages of an `invalid_settings` error (`error.data.errors`). */
export function fieldErrors(error: unknown): Record<string, string> | null {
  if (!error || typeof error !== "object") return null;
  const { code, data } = error as { code?: unknown; data?: unknown };
  if (code !== "invalid_settings" || !data || typeof data !== "object") return null;
  const errors = (data as { errors?: unknown }).errors;
  if (!errors || typeof errors !== "object") return null;
  return Object.fromEntries(Object.entries(errors).flatMap(([k, v]) => (typeof v === "string" ? [[k, v]] : [])));
}

/** Parse a JSON editor's text; never evaluates code. */
export function parseJson(text: string): { ok: true; value: unknown } | { ok: false; error: string } {
  try {
    return { ok: true, value: JSON.parse(text) as unknown };
  } catch (e) {
    return { ok: false, error: e instanceof Error ? e.message : String(e) };
  }
}
