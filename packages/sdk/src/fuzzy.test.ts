import { describe, expect, it } from "vitest";
import { fuzzyBest, fuzzyScore } from "./fuzzy";

const rank = (query: string, targets: string[]) =>
  targets
    .map((t) => ({ t, m: fuzzyScore(query, t) }))
    .filter((x) => x.m !== null)
    .sort((a, b) => b.m!.score - a.m!.score)
    .map((x) => x.t);

describe("fuzzyScore", () => {
  it("matches subsequences in order", () => {
    expect(fuzzyScore("nwtb", "New Tab")!.positions).toEqual([0, 2, 4, 6]);
    expect(fuzzyScore("ntb", "New Tab")).not.toBeNull();
  });

  it("returns null when characters are missing or out of order", () => {
    expect(fuzzyScore("xyz", "Go to Location…")).toBeNull();
    expect(fuzzyScore("ba", "ab")).toBeNull();
  });

  it("ranks word starts and prefixes first", () => {
    expect(rank("gtl", ["Git: Pull Latest", "Go to Location…", "Toggle Sidebar"])[0]).toBe("Go to Location…");
    expect(rank("split", ["Show Split Settings", "Split Pane", "Close Split Pane View"])[0]).toBe("Split Pane");
    expect(rank("tab", ["Close Other Tabs", "New Tab", "Table of contents"])[0]).toBe("Table of contents");
  });

  it("reports matched positions", () => {
    expect(fuzzyScore("gtl", "Go to Location…")!.positions).toEqual([0, 3, 6]);
    expect(fuzzyScore("pane", "Split Pane")!.positions).toEqual([6, 7, 8, 9]);
    const m = fuzzyScore("sp", "Show Split")!;
    for (const p of m.positions) expect("Show Split"[p]!.toLowerCase()).toMatch(/[sp]/);
  });

  it("ignores case", () => {
    expect(fuzzyScore("SPLIT", "split pane")).not.toBeNull();
    expect(fuzzyScore("split", "SPLIT PANE")!.positions).toEqual([0, 1, 2, 3, 4]);
  });

  it("matches everything with an empty query", () => {
    expect(fuzzyScore("", "anything")).toEqual({ score: 0, positions: [] });
    expect(fuzzyScore("   ", "anything")!.score).toBe(0);
  });

  it("prefers the label over secondary fields", () => {
    const label = fuzzyBest("home", ["Go: Home", "file:///Users/me"])!;
    const detail = fuzzyBest("users", ["Go: Home", "file:///Users/me"])!;
    expect(label.positions.length).toBe(4);
    expect(detail.positions).toEqual([]);
    expect(fuzzyBest("zzz", ["a", undefined])).toBeNull();
  });
});
