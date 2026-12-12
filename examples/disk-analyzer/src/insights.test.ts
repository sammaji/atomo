import { describe, expect, it } from "vitest";
import { sampleTree, usage } from "./fixtures";
import { categoryBreakdown, categoryOf, DEFAULT_CACHE_FOLDERS, findCaches, largestFiles, largestFolders, nameMatcher, unitemized } from "./insights";
import { indexUsage } from "./tree";

const index = indexUsage(sampleTree());

describe("largestFiles", () => {
  it("ranks the itemized files, largest first", () => {
    expect(largestFiles(index, 3).map((r) => [r.path, r.size])).toEqual([
      ["media/movie.mp4", 900],
      ["projects/app/node_modules/left-pad/index.js", 500],
      ["projects/lib/target/lib.rlib", 300],
    ]);
  });

  it("never lists folders or (other) groups", () => {
    const all = largestFiles(index, 100);
    expect(all).toHaveLength(11);
    expect(all.some((r) => r.name === "(other)" || r.name === "deep")).toBe(false);
  });

  it("handles n = 0 and trees without files", () => {
    expect(largestFiles(index, 0)).toEqual([]);
    expect(largestFiles(indexUsage(usage({ dir: "e", children: [] })), 5)).toEqual([]);
  });
});

describe("largestFolders", () => {
  it("ranks folders below the root and skips wrappers", () => {
    // `projects/app/node_modules` is all `left-pad`, `projects/lib` almost all `target`.
    expect(largestFolders(index, 7).map((r) => r.path)).toEqual(["projects", "media", "projects/app", "projects/app/node_modules/left-pad", "deep", "projects/lib/target", "projects/app/build"]);
    expect(largestFolders(index, 5)).toHaveLength(5);
  });

  it("lists wrappers when the threshold allows it", () => {
    expect(largestFolders(index, 20, 1.01).map((r) => r.path)).toContain("projects/app/node_modules");
  });
});

describe("categories", () => {
  it("classifies by extension", () => {
    expect(categoryOf("IMG_0001.HEIC")).toBe("images");
    expect(categoryOf("clip.mov")).toBe("video");
    expect(categoryOf("song.flac")).toBe("audio");
    expect(categoryOf("report.pdf")).toBe("documents");
    expect(categoryOf("README.md")).toBe("documents");
    expect(categoryOf("backup.tar.gz")).toBe("archives");
    expect(categoryOf("main.rs")).toBe("code");
    expect(categoryOf("Makefile")).toBe("other");
    expect(categoryOf("font.woff2")).toBe("other");
  });

  it("sums the itemized files per category and reports the rest", () => {
    const b = categoryBreakdown(index);
    expect(b.rows.map((r) => [r.category, r.bytes, r.files])).toEqual([
      ["video", 900, 1],
      ["code", 750, 5],
      ["other", 300, 1],
      ["archives", 200, 1],
      ["images", 50, 1],
      ["audio", 30, 1],
      ["documents", 5, 1],
    ]);
    expect(b.total).toBe(2755);
    expect(b.itemized).toBe(2235);
    expect(b.notItemized).toBe(520);
    expect(b.itemized + b.notItemized).toBe(b.total);
  });

  it("explains what is not itemized", () => {
    expect(unitemized(index)).toEqual({ otherGroups: 1, otherBytes: 20, otherItems: 15, deepFolders: 1, deepBytes: 500 });
  });
});

describe("caches", () => {
  it("matches names exactly or by glob, case-insensitively", () => {
    const m = nameMatcher(["node_modules", "*.tmp", " ", "Cache*"]);
    expect(m("node_modules")).toBe(true);
    expect(m("Node_Modules")).toBe(true);
    expect(m("node_modules2")).toBe(false);
    expect(m("x.tmp")).toBe(true);
    expect(m("x.tmp.bak")).toBe(false);
    expect(m("caches")).toBe(true);
    expect(m("")).toBe(false);
    expect(nameMatcher(["a.b"])("axb")).toBe(false);
  });

  it("finds cache folders once, without counting nested ones twice", () => {
    const r = findCaches(index, DEFAULT_CACHE_FOLDERS);
    expect(r.folders.map((f) => [f.path, f.size])).toEqual([
      ["projects/app/node_modules", 600],
      ["projects/lib/target", 300],
      ["projects/app/build", 100],
    ]);
    expect(r.bytes).toBe(1000);
  });

  it("never reports the scanned folder itself", () => {
    const tree = indexUsage(usage({ dir: "node_modules", children: [{ dir: "a", children: [{ file: "x", size: 1 }] }] }));
    expect(findCaches(tree, ["node_modules"]).folders).toEqual([]);
  });
});
