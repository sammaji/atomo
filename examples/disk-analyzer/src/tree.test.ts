import { describe, expect, it } from "vitest";
import { sampleTree, usage } from "./fixtures";
import { ancestry, indexUsage, isWithin, nodeId, OTHER_COLOR, removeNode, toChartData, type ChartData } from "./tree";

const H = "file:///home";

describe("indexUsage", () => {
  it("indexes every node with parent, depth and relative path", () => {
    const index = indexUsage(sampleTree());
    expect(index.rootId).toBe(H);
    expect(index.nodes.size).toBe(24);
    const leftPad = index.nodes.get(`${H}/projects/app/node_modules/left-pad`)!;
    expect(leftPad.depth).toBe(4);
    expect(leftPad.path).toBe("projects/app/node_modules/left-pad");
    expect(leftPad.parent).toBe(`${H}/projects/app/node_modules`);
    expect(index.nodes.get(H)!.children).toEqual([`${H}/projects`, `${H}/media`, `${H}/archive.zip`, `${H}/deep`, `${H}/notes.md`]);
  });

  it("gives (other) groups an ID of their own", () => {
    const index = indexUsage(sampleTree());
    const other = index.nodes.get(`${H}/media#(other)`)!;
    expect(other.node.uri).toBe(`${H}/media`);
    expect(index.nodes.get(`${H}/media`)!.node.kind).toBe("directory");
    expect(nodeId(other.node)).toBe(`${H}/media#(other)`);
  });

  it("answers ancestry questions", () => {
    const index = indexUsage(sampleTree());
    expect(ancestry(index, `${H}/projects/lib/main.rs`)).toEqual([H, `${H}/projects`, `${H}/projects/lib`, `${H}/projects/lib/main.rs`]);
    expect(ancestry(index, "nope")).toEqual([]);
    expect(isWithin(index, `${H}/projects/lib/main.rs`, `${H}/projects`)).toBe(true);
    expect(isWithin(index, `${H}/projects`, `${H}/projects`)).toBe(true);
    expect(isWithin(index, `${H}/media`, `${H}/projects`)).toBe(false);
  });
});

const count = (n: ChartData): number => 1 + (n.children ?? []).reduce((s, c) => s + count(c), 0);

describe("toChartData", () => {
  it("maps names, sizes and IDs and colors only (other) groups", () => {
    const chart = toChartData(indexUsage(sampleTree()), { detail: (n) => `${n.count} items` });
    expect(chart).toMatchObject({ id: H, label: "home", value: 2755, detail: "66 items" });
    expect(chart.color).toBeUndefined();
    const media = chart.children!.find((c) => c.label === "media")!;
    expect(media.children!.map((c) => c.label)).toEqual(["movie.mp4", "photo.jpg", "song.mp3", "(other)"]);
    expect(media.children![3]).toMatchObject({ id: `${H}/media#(other)`, value: 20, color: OTHER_COLOR });
    expect(chart.children!.find((c) => c.label === "notes.md")!.children).toBeUndefined();
    expect(count(chart)).toBe(24);
  });

  it("keeps the shallow levels within the node budget", () => {
    const chart = toChartData(indexUsage(sampleTree()), { maxNodes: 6 });
    expect(count(chart)).toBe(6);
    // Root + its five children: nothing deeper.
    expect(chart.children!.every((c) => c.children === undefined)).toBe(true);
    // Values still include everything below.
    expect(chart.children![0]!.value).toBe(1050);
  });
});

describe("removeNode", () => {
  it("drops the node and shrinks its ancestors", () => {
    const index = indexUsage(sampleTree());
    const root = removeNode(index, `${H}/projects/app/node_modules`);
    expect(root.size).toBe(2755 - 600);
    expect(root.count).toBe(66 - 2);
    const after = indexUsage(root);
    expect(after.nodes.has(`${H}/projects/app/node_modules`)).toBe(false);
    expect(after.nodes.has(`${H}/projects/app/node_modules/left-pad`)).toBe(false);
    expect(after.nodes.get(`${H}/projects/app`)!.node.size).toBe(140);
    expect(after.nodes.get(`${H}/projects`)!.node.size).toBe(450);
    // Siblings are untouched (same objects).
    expect(after.nodes.get(`${H}/media`)!.node).toBe(index.nodes.get(`${H}/media`)!.node);
  });

  it("leaves the tree alone for the root or an unknown ID", () => {
    const index = indexUsage(usage({ dir: "x", children: [{ file: "a", size: 1 }] }));
    const root = index.nodes.get(index.rootId)!.node;
    expect(removeNode(index, index.rootId)).toBe(root);
    expect(removeNode(index, "file:///nope")).toBe(root);
  });
});
