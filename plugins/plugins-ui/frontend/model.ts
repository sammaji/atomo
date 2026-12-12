// Pure helpers for the Plugins view: what each plugin contributes and owns.

import type { PluginInfo, RegistrySnapshot } from "@atomo/sdk";
import type { AuditEntry } from "../../../packages/shell/src/protocol/generated/AuditEntry";
import type { OpActivityEntry } from "../../../packages/shell/src/protocol/generated/OpActivityEntry";

export type Tone = "neutral" | "accent" | "success" | "warning" | "danger" | "info";

export function stateTone(state: PluginInfo["state"], frontend?: string): Tone {
  if (frontend === "failed") return "danger";
  switch (state) {
    case "active":
      return "success";
    case "resolved":
    case "activating":
      return "info";
    case "failed":
    case "invalid":
      return "danger";
    case "unresolved":
      return "warning";
    default:
      return "neutral";
  }
}

export interface ContributionGroup {
  point: string;
  /** IDs or titles of the contributed items. */
  items: string[];
}

function describe(value: unknown): string[] {
  if (Array.isArray(value)) return value.map((v) => label(v));
  if (value && typeof value === "object") {
    // Keyed points (menus: menuId → items).
    return Object.entries(value as Record<string, unknown>).map(([k, v]) => (Array.isArray(v) ? `${k} (${v.length})` : k));
  }
  return [String(value)];
}

function label(v: unknown): string {
  if (v && typeof v === "object") {
    const o = v as Record<string, unknown>;
    for (const k of ["id", "command", "scheme", "title", "label"]) if (typeof o[k] === "string") return o[k] as string;
  }
  return typeof v === "string" ? v : JSON.stringify(v);
}

/** Contributions of `id`, grouped by extension point (commands and settings included). */
export function contributionsOf(snapshot: RegistrySnapshot, id: string): ContributionGroup[] {
  const out: ContributionGroup[] = [];
  const commands = snapshot.commands.filter((c) => c.plugin === id).map((c) => `${c.id} — ${c.title}`);
  if (commands.length) out.push({ point: "commands", items: commands });
  const settings = Object.entries(snapshot.settings)
    .filter(([, s]) => s.plugin === id)
    .map(([k]) => k);
  if (settings.length) out.push({ point: "settings", items: settings });
  for (const [point, list] of Object.entries(snapshot.contributions)) {
    if (point === "commands" || point === "settings") continue;
    const items = list.filter((c) => c.plugin === id).flatMap((c) => describe(c.value));
    if (items.length) out.push({ point, items });
  }
  return out.sort((a, b) => a.point.localeCompare(b.point));
}

/** Plugins whose hard dependencies include `id`. */
export function dependents(snapshot: RegistrySnapshot, id: string): PluginInfo[] {
  return snapshot.plugins.filter((p) => p.dependencies.includes(id));
}

/** Plugins waiting for approval first, then by name. */
export function byApprovalThenName(a: PluginInfo, b: PluginInfo): number {
  return Number(!!b.needsConsent) - Number(!!a.needsConsent) || (a.displayName || a.id).localeCompare(b.displayName || b.id);
}

export function matches(p: PluginInfo, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return [p.id, p.displayName, p.description, p.state, p.tier].some((s) => s.toLowerCase().includes(q));
}

export type ActivityRow = { key: string; timeMs: number } & ({ kind: "op"; entry: OpActivityEntry } | { kind: "audit"; entry: AuditEntry });

/** The plugin's activity: operations it ran and broker decisions about it, newest first. */
export function activityOf(plugin: string, audit: readonly AuditEntry[], ops: readonly OpActivityEntry[], limit: number): ActivityRow[] {
  const rows: ActivityRow[] = [
    ...ops.filter((o) => o.principal === plugin).map((entry): ActivityRow => ({ key: `op:${entry.id}`, timeMs: entry.timeMs, kind: "op", entry })),
    ...audit.filter((a) => a.principal === plugin).map((entry): ActivityRow => ({ key: `a:${entry.id}`, timeMs: entry.timeMs, kind: "audit", entry })),
  ];
  return rows.sort((a, b) => b.timeMs - a.timeMs).slice(0, limit);
}
