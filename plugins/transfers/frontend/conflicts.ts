// The conflict dialog's model: walk the plan's
// conflicts one by one; a decision may apply to every remaining conflict that
// allows it. The result is `ops.apply {planId, resolutions}`.

import type { ConflictPolicy, OpConflict, OpResolutions } from "@atomo/sdk";

export const POLICY_LABELS: Record<Exclude<ConflictPolicy, "ask">, string> = {
  skip: "Skip",
  keepBoth: "Keep Both",
  replace: "Replace",
  replaceIfNewer: "Replace if Newer",
  mergeFolders: "Merge",
};

/** Button order: safest first. */
const ORDER: ConflictPolicy[] = ["skip", "keepBoth", "replaceIfNewer", "mergeFolders", "replace"];

export function choicesFor(conflict: OpConflict): Array<Exclude<ConflictPolicy, "ask">> {
  return ORDER.filter((p): p is Exclude<ConflictPolicy, "ask"> => p !== "ask" && conflict.allowed.includes(p));
}

export interface ConflictSession {
  conflicts: readonly OpConflict[];
  byId: Readonly<Record<string, ConflictPolicy>>;
  /** "Apply to all" fallback for conflicts a re-plan discovers (e.g. inside merged folders). */
  all?: ConflictPolicy;
}

export function startSession(conflicts: readonly OpConflict[]): ConflictSession {
  return { conflicts, byId: {} };
}

export function current(s: ConflictSession): OpConflict | undefined {
  return s.conflicts.find((c) => s.byId[c.id] === undefined);
}

export function remaining(s: ConflictSession): number {
  return s.conflicts.filter((c) => s.byId[c.id] === undefined).length;
}

/** Decide the current conflict (and, with `applyToAll`, every remaining one that allows `policy`). */
export function decide(s: ConflictSession, policy: ConflictPolicy, applyToAll = false): ConflictSession {
  const now = current(s);
  if (!now) return s;
  const byId: Record<string, ConflictPolicy> = { ...s.byId, [now.id]: policy };
  if (applyToAll) {
    for (const c of s.conflicts) if (byId[c.id] === undefined && c.allowed.includes(policy)) byId[c.id] = policy;
  }
  // Merging is about folders: files found inside them must still be asked about.
  const all = applyToAll && policy !== "mergeFolders" ? policy : s.all;
  return { ...s, byId, all };
}

export function done(s: ConflictSession): boolean {
  return current(s) === undefined;
}

export function toResolutions(s: ConflictSession): OpResolutions {
  const out: OpResolutions = { byId: { ...s.byId } };
  if (s.all) out.all = s.all;
  return out;
}
