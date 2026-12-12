// The scan result as the views use it: every node by a stable ID, the chart
// data, and edits after something was moved to the Trash.

import type { UsageNode } from "@atomo/sdk";

/** The name `vfs.diskUsage` gives a group of a folder's small children. */
export const OTHER_NAME = "(other)";

export interface IndexedNode {
  id: string;
  node: UsageNode;
  parent: string | null;
  depth: number;
  /** Path below the scanned folder, `/`-separated (empty for the root). */
  path: string;
  children: string[];
}

export interface UsageIndex {
  rootId: string;
  nodes: Map<string, IndexedNode>;
}

export function isOther(node: UsageNode): boolean {
  return node.kind === "special" && node.name === OTHER_NAME;
}

export function isFolder(node: UsageNode): boolean {
  return node.kind === "directory";
}

/**
 * URIs identify entries; an `(other)` group carries its parent's URI, so it
 * gets a suffix that no real child URI can have.
 */
export function nodeId(node: UsageNode): string {
  return isOther(node) ? `${node.uri}#${OTHER_NAME}` : node.uri;
}

/** Index the tree breadth-first (iterative: scans can be deep). */
export function indexUsage(root: UsageNode): UsageIndex {
  const rootId = nodeId(root);
  const nodes = new Map<string, IndexedNode>();
  nodes.set(rootId, { id: rootId, node: root, parent: null, depth: 0, path: "", children: [] });
  const queue: IndexedNode[] = [nodes.get(rootId)!];
  for (let q = 0; q < queue.length; q++) {
    const at = queue[q]!;
    for (const child of at.node.children) {
      const id = nodeId(child);
      if (nodes.has(id)) continue;
      const entry: IndexedNode = { id, node: child, parent: at.id, depth: at.depth + 1, path: at.path ? `${at.path}/${child.name}` : child.name, children: [] };
      nodes.set(id, entry);
      at.children.push(id);
      queue.push(entry);
    }
  }
  return { rootId, nodes };
}

/** IDs from the root down to `id`, both included; empty when `id` is unknown. */
export function ancestry(index: UsageIndex, id: string): string[] {
  const out: string[] = [];
  let at = index.nodes.get(id);
  while (at) {
    out.push(at.id);
    at = at.parent === null ? undefined : index.nodes.get(at.parent);
  }
  return out.reverse();
}

/** `id` is `ancestor` or lies below it. */
export function isWithin(index: UsageIndex, id: string, ancestor: string): boolean {
  let at = index.nodes.get(id);
  while (at) {
    if (at.id === ancestor) return true;
    at = at.parent === null ? undefined : index.nodes.get(at.parent);
  }
  return false;
}

/** The node as a chart sees it (the same shape as `@atomo/ui`'s `ChartNode`). */
export interface ChartData {
  id: string;
  label: string;
  value: number;
  color?: string;
  detail?: string;
  children?: ChartData[];
}

export interface ChartOptions {
  /** Nodes past this budget (breadth-first) are left out; their sizes still count in their ancestors. */
  maxNodes?: number;
  /** Tooltip line per node. */
  detail?(node: UsageNode): string | undefined;
}

/** Design token for `(other)` groups: they are not one thing, so they get no branch color. */
export const OTHER_COLOR = "var(--color-muted-foreground)";

/**
 * The chart tree. Hosts reject trees past their node limit, so the budget
 * keeps the shallow levels (what the chart shows first) and drops the deep
 * tail.
 */
export function toChartData(index: UsageIndex, options: ChartOptions = {}): ChartData {
  const maxNodes = Math.max(1, options.maxNodes ?? 20_000);
  const kept = new Set<string>();
  const queue = [index.rootId];
  for (let q = 0; q < queue.length && kept.size < maxNodes; q++) {
    const id = queue[q]!;
    kept.add(id);
    queue.push(...index.nodes.get(id)!.children);
  }
  const build = (id: string): ChartData => {
    const { node, children } = index.nodes.get(id)!;
    const out: ChartData = { id, label: node.name, value: node.size };
    const detail = options.detail?.(node);
    if (detail) out.detail = detail;
    if (isOther(node)) out.color = OTHER_COLOR;
    const shown = children.filter((c) => kept.has(c));
    if (shown.length) out.children = shown.map(build);
    return out;
  };
  return build(index.rootId);
}

/**
 * The tree without the node `id` (after it was moved to the Trash): its
 * ancestors shrink by its size and item count. Returns the same tree when
 * `id` is the root or unknown.
 */
export function removeNode(index: UsageIndex, id: string): UsageNode {
  const path = ancestry(index, id);
  const root = index.nodes.get(index.rootId)!.node;
  if (path.length < 2) return root;
  const gone = index.nodes.get(id)!.node;
  const rebuild = (depth: number): UsageNode => {
    const node = index.nodes.get(path[depth]!)!.node;
    const nextId = path[depth + 1]!;
    const children =
      depth + 1 === path.length - 1
        ? node.children.filter((c) => nodeId(c) !== nextId)
        : node.children.map((c) => (nodeId(c) === nextId ? rebuild(depth + 1) : c));
    return { ...node, size: Math.max(0, node.size - gone.size), count: Math.max(0, node.count - gone.count), children };
  };
  return rebuild(0);
}
