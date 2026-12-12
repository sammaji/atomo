// The stacks: gt's tracked branches as a tree under each trunk, joined with
// what git knows about each branch and the PR gt last fetched for it.

import type { LocalBranch, PullRequest, TrackedBranch } from "./parse";

export interface StackNode extends TrackedBranch {
  /** Children, most recently committed first. */
  children: string[];
  /** The branch's ref; null if gt tracks a branch that no longer exists. */
  local: LocalBranch | null;
  pr: PullRequest | null;
}

export interface Stacks {
  trunks: string[];
  nodes: Map<string, StackNode>;
  /** Local branches gt doesn't track. */
  untracked: LocalBranch[];
}

export function buildStacks(tracked: readonly TrackedBranch[], locals: readonly LocalBranch[], prs: ReadonlyMap<string, PullRequest>): Stacks {
  const byName = new Map(locals.map((b) => [b.name, b]));
  const nodes = new Map<string, StackNode>();
  for (const t of tracked) nodes.set(t.name, { ...t, children: [], local: byName.get(t.name) ?? null, pr: prs.get(t.name) ?? null });
  const time = (name: string) => nodes.get(name)?.local?.time ?? 0;
  for (const node of nodes.values()) {
    if (node.parent && nodes.has(node.parent)) nodes.get(node.parent)!.children.push(node.name);
  }
  for (const node of nodes.values()) node.children.sort((a, b) => time(b) - time(a) || a.localeCompare(b));
  // A branch whose parent gt no longer tracks is shown at the top level, like a trunk.
  const trunks = [...nodes.values()].filter((n) => n.trunk || !n.parent || !nodes.has(n.parent)).map((n) => n.name);
  const untracked = locals.filter((b) => !nodes.has(b.name)).sort((a, b) => b.time - a.time);
  return { trunks, nodes, untracked };
}

/** Every branch stacked on `name`, at any depth. */
export function descendants(stacks: Stacks, name: string): Set<string> {
  const out = new Set<string>();
  const walk = (n: string) => {
    for (const c of stacks.nodes.get(n)?.children ?? []) {
      if (out.has(c)) continue;
      out.add(c);
      walk(c);
    }
  };
  walk(name);
  return out;
}

/** The branches `name` could be moved onto: tracked, and not itself, its parent or above it. */
export function moveTargets(stacks: Stacks, name: string): string[] {
  const above = descendants(stacks, name);
  const node = stacks.nodes.get(name);
  return [...stacks.nodes.keys()].filter((n) => n !== name && n !== node?.parent && !above.has(n));
}

