// Layout math for hierarchy charts (Treemap, Sunburst). Pure and DOM-free so
// it can be tested and reused; the components only draw what this returns.

export interface ChartNode {
  id: string;
  label: string;
  /** Size of the node, including its children (e.g. bytes). */
  value: number;
  /** Any CSS color in-realm; sandboxed views may only pass `var(--color-…)` tokens. */
  color?: string;
  /** An extra line for the tooltip. */
  detail?: string;
  children?: readonly ChartNode[];
}

export interface HierarchyChartProps {
  root: ChartNode;
  /** The node shown as the whole chart (zoom). Controlled when set; otherwise internal. */
  focusId?: string;
  onFocusChange?(id: string): void;
  selectedId?: string | null;
  onSelect?(id: string): void;
  /** Double click or Enter: e.g. open the item. */
  onActivate?(id: string): void;
  /** Levels drawn below the focus (Treemap default 3, Sunburst default 4). */
  maxDepth?: number;
  valueFormat?: "bytes" | "number";
  "aria-label": string;
  className?: string;
}

export interface IndexedNode {
  node: ChartNode;
  parent: string | null;
  depth: number;
}

/** Every node by ID (the first one wins when IDs repeat). Iterative, so deep trees are fine. */
export function indexTree(root: ChartNode): Map<string, IndexedNode> {
  const index = new Map<string, IndexedNode>();
  const stack: IndexedNode[] = [{ node: root, parent: null, depth: 0 }];
  while (stack.length) {
    const entry = stack.pop()!;
    if (index.has(entry.node.id)) continue;
    index.set(entry.node.id, entry);
    const children = entry.node.children ?? [];
    for (let i = children.length - 1; i >= 0; i--) stack.push({ node: children[i]!, parent: entry.node.id, depth: entry.depth + 1 });
  }
  return index;
}

/** The breadcrumb from `root` to the node `id` (both included); empty when it is not in the tree. */
export function pathTo(root: ChartNode, id: string, index: Map<string, IndexedNode> = indexTree(root)): ChartNode[] {
  const path: ChartNode[] = [];
  let at = index.get(id);
  while (at) {
    path.push(at.node);
    at = at.parent === null ? undefined : index.get(at.parent);
  }
  return path.reverse();
}

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

const positive = (v: number) => Number.isFinite(v) && v > 0;

/**
 * Squarified treemap (Bruls, Huizing, van Wijk): rows of rectangles kept as
 * close to square as possible. Returns one rect per input value, in input
 * order; zero, negative and non-finite values get `null`.
 */
export function squarify(values: readonly number[], rect: Rect): Array<Rect | null> {
  const out: Array<Rect | null> = values.map(() => null);
  const order = values.map((_, i) => i).filter((i) => positive(values[i]!));
  order.sort((a, b) => values[b]! - values[a]!);
  const total = order.reduce((s, i) => s + values[i]!, 0);
  if (total <= 0 || rect.w <= 0 || rect.h <= 0) return out;
  const scale = (rect.w * rect.h) / total;
  let { x, y, w, h } = rect;
  let start = 0;
  while (start < order.length) {
    const side = Math.min(w, h);
    let rowSum = 0;
    let end = start;
    let worst = Infinity;
    while (end < order.length) {
      const area = values[order[end]!]! * scale;
      const sum = rowSum + area;
      // Sorted largest first: the row's largest is its first, its smallest the newest.
      const max = values[order[start]!]! * scale;
      const min = area;
      const s2 = side * side;
      const next = Math.max((s2 * max) / (sum * sum), (sum * sum) / (s2 * min));
      if (next > worst) break;
      worst = next;
      rowSum = sum;
      end++;
    }
    const thickness = side > 0 ? rowSum / side : 0;
    let offset = 0;
    for (let k = start; k < end; k++) {
      const i = order[k]!;
      const len = thickness > 0 ? (values[i]! * scale) / thickness : 0;
      out[i] = w >= h ? { x, y: y + offset, w: thickness, h: len } : { x: x + offset, y, w: len, h: thickness };
      offset += len;
    }
    if (w >= h) {
      x += thickness;
      w -= thickness;
    } else {
      y += thickness;
      h -= thickness;
    }
    start = end;
  }
  return out;
}

export interface TreemapCell extends Rect {
  node: ChartNode;
  /** 0 = the focus. */
  depth: number;
  /** Height of the label band at the top of a parent cell (0 when none). */
  header: number;
}

export interface TreemapOptions {
  maxDepth?: number;
  /** Inset of children inside their parent, in px. */
  padding?: number;
  /** Label band of parent cells, in px; drawn only when the cell is tall enough. */
  headerHeight?: number;
  /** Cells smaller than this (px²) are dropped with their subtrees. */
  minArea?: number;
}

/** Flat list of cells, parents before their children. */
export function treemapLayout(focus: ChartNode, rect: Rect, options: TreemapOptions = {}): TreemapCell[] {
  const maxDepth = options.maxDepth ?? 3;
  const padding = options.padding ?? 2;
  const headerHeight = options.headerHeight ?? 18;
  const minArea = options.minArea ?? 16;
  const cells: TreemapCell[] = [];
  const queue: Array<{ node: ChartNode; rect: Rect; depth: number }> = [{ node: focus, rect, depth: 0 }];
  for (let q = 0; q < queue.length; q++) {
    const { node, rect: r, depth } = queue[q]!;
    if (r.w * r.h < minArea) continue;
    const children = node.children ?? [];
    const expand = depth < maxDepth && children.length > 0;
    const header = expand && depth > 0 && r.h > headerHeight * 2 && r.w > 24 ? headerHeight : 0;
    cells.push({ node, depth, header, ...r });
    if (!expand) continue;
    const inset = depth === 0 ? 0 : padding;
    const inner: Rect = { x: r.x + inset, y: r.y + header + (header ? 0 : inset), w: r.w - 2 * inset, h: r.h - header - (header ? inset : 2 * inset) };
    if (inner.w <= 0 || inner.h <= 0) continue;
    const rects = squarify(
      children.map((c) => c.value),
      inner,
    );
    rects.forEach((cr, i) => {
      if (cr) queue.push({ node: children[i]!, rect: cr, depth: depth + 1 });
    });
  }
  return cells;
}

export interface SunburstArc {
  node: ChartNode;
  /** 0 = the focus, drawn as the center disk. */
  depth: number;
  /** Angles in radians, clockwise from 12 o'clock. */
  a0: number;
  a1: number;
  /** Radii in rings: depth d spans [d, d + 1) except the center disk [0, 1). */
  r0: number;
  r1: number;
}

export interface SunburstOptions {
  maxDepth?: number;
  /** Arcs narrower than this (radians) are dropped with their subtrees. */
  minAngle?: number;
}

/** Flat list of arcs, parents before their children. Scale radii by `radius / (maxDepth + 1)` to draw. */
export function sunburstLayout(focus: ChartNode, options: SunburstOptions = {}): SunburstArc[] {
  const maxDepth = options.maxDepth ?? 4;
  const minAngle = options.minAngle ?? 0.005;
  const arcs: SunburstArc[] = [{ node: focus, depth: 0, a0: 0, a1: Math.PI * 2, r0: 0, r1: 1 }];
  for (let q = 0; q < arcs.length; q++) {
    const parent = arcs[q]!;
    if (parent.depth >= maxDepth) continue;
    const children = parent.node.children ?? [];
    const total = Math.max(
      parent.node.value,
      children.reduce((s, c) => s + (positive(c.value) ? c.value : 0), 0),
    );
    if (!positive(total)) continue;
    const span = parent.a1 - parent.a0;
    let a = parent.a0;
    for (const child of children) {
      if (!positive(child.value)) continue;
      const da = (span * child.value) / total;
      if (da >= minAngle) arcs.push({ node: child, depth: parent.depth + 1, a0: a, a1: a + da, r0: parent.depth + 1, r1: parent.depth + 2 });
      a += da;
    }
  }
  return arcs;
}

const num = (v: number) => {
  const text = v.toFixed(2);
  return text === "-0.00" ? "0.00" : text;
};
const pt = (cx: number, cy: number, r: number, a: number) => `${num(cx + r * Math.sin(a))} ${num(cy - r * Math.cos(a))}`;

/** SVG path of an annular sector; a full turn becomes a ring (or a disk when `r0` is 0). */
export function arcPath(cx: number, cy: number, a0: number, a1: number, r0: number, r1: number): string {
  const span = a1 - a0;
  if (span >= Math.PI * 2 - 1e-6) {
    // Two half arcs: one arc command cannot start and end at the same point.
    const outer = `M ${pt(cx, cy, r1, 0)} A ${r1} ${r1} 0 1 1 ${pt(cx, cy, r1, Math.PI)} A ${r1} ${r1} 0 1 1 ${pt(cx, cy, r1, 0)} Z`;
    if (r0 <= 0) return outer;
    return `${outer} M ${pt(cx, cy, r0, 0)} A ${r0} ${r0} 0 1 0 ${pt(cx, cy, r0, Math.PI)} A ${r0} ${r0} 0 1 0 ${pt(cx, cy, r0, 0)} Z`;
  }
  const large = span > Math.PI ? 1 : 0;
  const outer = `M ${pt(cx, cy, r1, a0)} A ${r1} ${r1} 0 ${large} 1 ${pt(cx, cy, r1, a1)}`;
  if (r0 <= 0) return `${outer} L ${num(cx)} ${num(cy)} Z`;
  return `${outer} L ${pt(cx, cy, r0, a1)} A ${r0} ${r0} 0 ${large} 0 ${pt(cx, cy, r0, a0)} Z`;
}

const UNITS = ["bytes", "KB", "MB", "GB", "TB", "PB"];

/** Bytes in decimal units like the file lists (1 KB = 1000 bytes), or a grouped number. */
export function formatValue(v: number, format: "bytes" | "number" = "number"): string {
  if (!Number.isFinite(v)) return "";
  if (format === "number") return Math.round(v).toLocaleString("en-US");
  if (v < 1000) return `${v} ${v === 1 ? "byte" : "bytes"}`;
  let n = v;
  let u = 0;
  while (n >= 1000 && u < UNITS.length - 1) {
    n /= 1000;
    u++;
  }
  return `${n < 10 ? n.toFixed(1) : Math.round(n)} ${UNITS[u]}`;
}

/** Categorical colors from the theme, so charts follow the color theme. */
export const CHART_PALETTE: readonly string[] = [
  "var(--color-folder)",
  "var(--color-image)",
  "var(--color-code)",
  "var(--color-audio)",
  "var(--color-video)",
  "var(--color-archive)",
  "var(--color-document)",
  "var(--color-font)",
  "var(--color-info)",
  "var(--color-warning)",
  "var(--color-success)",
  "var(--color-application)",
];

/** A node's own color, or its top-level branch's palette color, lighter with depth. */
export function nodeColor(node: ChartNode, topLevelIndex: number, depth: number): { fill: string; opacity: number } {
  const fill = node.color ?? CHART_PALETTE[((topLevelIndex % CHART_PALETTE.length) + CHART_PALETTE.length) % CHART_PALETTE.length]!;
  return { fill, opacity: Math.max(0.35, 0.95 - depth * 0.15) };
}

/** For each node under `focus`: the index of the focus child it descends from (the color branch). */
export function branchIndex(focus: ChartNode): Map<string, number> {
  const out = new Map<string, number>();
  const stack: Array<{ node: ChartNode; branch: number }> = [];
  (focus.children ?? []).forEach((c, i) => stack.push({ node: c, branch: i }));
  while (stack.length) {
    const { node, branch } = stack.pop()!;
    if (out.has(node.id)) continue;
    out.set(node.id, branch);
    for (const c of node.children ?? []) stack.push({ node: c, branch });
  }
  return out;
}

/** Share of `value` in `total`, as "12.3 %". */
export function percentOf(value: number, total: number): string {
  if (!positive(total)) return "";
  const p = (value / total) * 100;
  return `${p < 10 ? p.toFixed(1) : Math.round(p)} %`;
}
