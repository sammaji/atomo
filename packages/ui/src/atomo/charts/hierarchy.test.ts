import { describe, expect, it } from "vitest";
import { arcPath, formatValue, indexTree, nodeColor, pathTo, squarify, sunburstLayout, treemapLayout, type ChartNode } from "./hierarchy";

const leaf = (id: string, value: number): ChartNode => ({ id, label: id, value });
const node = (id: string, children: ChartNode[]): ChartNode => ({ id, label: id, value: children.reduce((s, c) => s + c.value, 0), children });

/** A tree of about `n` nodes, a few levels deep. */
function bigTree(n: number): ChartNode {
  let made = 0;
  const build = (id: string, depth: number): ChartNode => {
    made++;
    if (depth === 4 || made >= n) return leaf(id, 1 + ((made * 7919) % 1000));
    const kids: ChartNode[] = [];
    for (let i = 0; i < 9 && made < n; i++) kids.push(build(`${id}/${i}`, depth + 1));
    return node(id, kids);
  };
  return build("r", 0);
}

describe("squarify", () => {
  it("fills the rect, keeps input order and skips empty values", () => {
    const values = [6, 6, 4, 3, 2, 2, 1, 0, -3];
    const rect = { x: 10, y: 20, w: 600, h: 400 };
    const rects = squarify(values, rect);
    expect(rects[7]).toBeNull();
    expect(rects[8]).toBeNull();
    const total = values.filter((v) => v > 0).reduce((s, v) => s + v, 0);
    let area = 0;
    rects.forEach((r, i) => {
      if (!r) return;
      area += r.w * r.h;
      expect(r.w * r.h).toBeCloseTo((values[i]! / total) * rect.w * rect.h, 6);
      expect(r.x).toBeGreaterThanOrEqual(rect.x - 1e-9);
      expect(r.y + r.h).toBeLessThanOrEqual(rect.y + rect.h + 1e-6);
      expect(Math.max(r.w / r.h, r.h / r.w)).toBeLessThan(4);
    });
    expect(area).toBeCloseTo(rect.w * rect.h, 6);
  });

  it("returns nothing for an empty rect", () => {
    expect(squarify([1, 2], { x: 0, y: 0, w: 0, h: 10 })).toEqual([null, null]);
  });
});

describe("treemapLayout", () => {
  const tree = node("r", [node("a", [leaf("a1", 50), leaf("a2", 30), node("a3", [leaf("a3x", 10)])]), leaf("b", 10), leaf("tiny", 0.0001)]);

  it("respects maxDepth and drops cells below minArea", () => {
    const cells = treemapLayout(tree, { x: 0, y: 0, w: 400, h: 300 }, { maxDepth: 2, minArea: 4 });
    const ids = cells.map((c) => c.node.id);
    expect(ids[0]).toBe("r");
    expect(ids).toContain("a1");
    expect(ids).toContain("a3");
    expect(ids).not.toContain("a3x");
    expect(ids).not.toContain("tiny");
    expect(Math.max(...cells.map((c) => c.depth))).toBe(2);
  });

  it("nests children inside their parent, below its header", () => {
    const cells = treemapLayout(tree, { x: 0, y: 0, w: 400, h: 300 });
    const a = cells.find((c) => c.node.id === "a")!;
    expect(a.header).toBeGreaterThan(0);
    for (const c of cells.filter((c) => c.node.id.startsWith("a") && c.node.id !== "a")) {
      expect(c.x).toBeGreaterThanOrEqual(a.x);
      expect(c.y).toBeGreaterThanOrEqual(a.y + a.header);
      expect(c.x + c.w).toBeLessThanOrEqual(a.x + a.w + 1e-6);
    }
  });

  it("lays out 5000 nodes quickly", () => {
    const big = bigTree(5000);
    const t0 = performance.now();
    const cells = treemapLayout(big, { x: 0, y: 0, w: 1200, h: 800 }, { maxDepth: 4 });
    const arcs = sunburstLayout(big, { maxDepth: 4 });
    expect(performance.now() - t0).toBeLessThan(50);
    expect(cells.length).toBeGreaterThan(100);
    expect(arcs.length).toBeGreaterThan(100);
  });
});

describe("sunburstLayout", () => {
  it("gives children angles proportional to their value", () => {
    const tree = node("r", [leaf("a", 3), node("b", [leaf("b1", 1)]), leaf("z", 0)]);
    const arcs = sunburstLayout(tree, { maxDepth: 3 });
    const a = arcs.find((x) => x.node.id === "a")!;
    const b = arcs.find((x) => x.node.id === "b")!;
    expect(a.a1 - a.a0).toBeCloseTo((Math.PI * 2 * 3) / 4);
    expect(b.a1 - b.a0).toBeCloseTo((Math.PI * 2) / 4);
    expect(arcs.find((x) => x.node.id === "z")).toBeUndefined();
    const b1 = arcs.find((x) => x.node.id === "b1")!;
    expect([b1.a0, b1.a1]).toEqual([b.a0, b.a1]);
    expect([b1.r0, b1.r1]).toEqual([2, 3]);
    const top = arcs.filter((x) => x.depth === 1).reduce((s, x) => s + x.a1 - x.a0, 0);
    expect(top).toBeLessThanOrEqual(Math.PI * 2 + 1e-9);
  });

  it("drops narrow arcs with their subtrees and stops at maxDepth", () => {
    const tree = node("r", [leaf("big", 10_000), node("small", [leaf("s1", 1)]), node("deep", [node("d1", [leaf("d2", 5000)])])]);
    const ids = sunburstLayout(tree, { maxDepth: 2, minAngle: 0.01 }).map((a) => a.node.id);
    expect(ids).not.toContain("small");
    expect(ids).not.toContain("s1");
    expect(ids).toContain("d1");
    expect(ids).not.toContain("d2");
  });
});

describe("arcPath", () => {
  it("draws a full ring as two closed circles and a disk without a hole", () => {
    const ring = arcPath(50, 50, 0, Math.PI * 2, 10, 20);
    expect(ring.match(/Z/g)).toHaveLength(2);
    expect(ring).not.toContain("NaN");
    expect(arcPath(50, 50, 0, Math.PI * 2, 0, 20).match(/Z/g)).toHaveLength(1);
    const wedge = arcPath(0, 0, 0, Math.PI / 2, 0, 10);
    expect(wedge).toMatch(/^M 0\.00 -10\.00 A 10 10 0 0 1 10\.00 0\.00 L 0\.00 0\.00 Z$/);
    expect(arcPath(0, 0, 0, Math.PI * 1.5, 5, 10)).toContain(" 0 1 1 ");
  });
});

describe("tree helpers", () => {
  const tree = node("r", [node("a", [leaf("a1", 1)]), leaf("b", 2), leaf("a", 9)]);

  it("indexes nodes, keeping the first of duplicate IDs", () => {
    const index = indexTree(tree);
    expect(index.get("a1")).toMatchObject({ parent: "a", depth: 2 });
    expect(index.get("a")!.node.children).toHaveLength(1);
  });

  it("returns the breadcrumb path", () => {
    expect(pathTo(tree, "a1").map((n) => n.id)).toEqual(["r", "a", "a1"]);
    expect(pathTo(tree, "r").map((n) => n.id)).toEqual(["r"]);
    expect(pathTo(tree, "nope")).toEqual([]);
  });

  it("formats values", () => {
    expect(formatValue(1, "bytes")).toBe("1 byte");
    expect(formatValue(999, "bytes")).toBe("999 bytes");
    expect(formatValue(1500, "bytes")).toBe("1.5 KB");
    expect(formatValue(3_400_000_000, "bytes")).toBe("3.4 GB");
    expect(formatValue(123_456_789, "bytes")).toBe("123 MB");
    expect(formatValue(12345.6)).toBe("12,346");
  });

  it("colors by branch with a theme token unless the node has its own color", () => {
    expect(nodeColor(leaf("x", 1), 0, 0).fill).toMatch(/^var\(--color-/);
    expect(nodeColor({ ...leaf("x", 1), color: "red" }, 3, 1).fill).toBe("red");
    expect(nodeColor(leaf("x", 1), 0, 3).opacity).toBeLessThan(nodeColor(leaf("x", 1), 0, 0).opacity);
  });
});
