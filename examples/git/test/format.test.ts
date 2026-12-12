import { describe, expect, it } from "vitest";
import type { StatusEntry } from "../src/git/porcelain";
import { fileId, fileTree, folderIds, parseFileId, relativeTime, statusCode, statusLabel, trackLabel } from "../src/ui/format";

const entry = (path: string, worktree: StatusEntry["worktree"] = "M", index: StatusEntry["index"] = "."): StatusEntry => ({ kind: "ordinary", path, index, worktree, submodule: false });

describe("fileTree", () => {
  it("nests files by folder and merges single-child folders", () => {
    const tree = fileTree([entry("src/git/a.ts"), entry("src/git/b.ts"), entry("README.md"), entry("src/ui/x.tsx", "D")], "unstaged");
    expect(tree.map((n) => n.label)).toEqual(["src", "README.md"]);
    const src = tree[0]!;
    expect(src.children!.map((n) => n.label)).toEqual(["git", "ui"]);
    expect(src.children![1]!.children![0]).toMatchObject({ label: "x.tsx", trailing: "D", icon: "trash" });
    const deep = fileTree([entry("a/b/c/d.txt")], "staged");
    expect(deep[0]!.label).toBe("a/b/c");
    expect(folderIds(deep)).toHaveLength(1);
  });

  it("round-trips file IDs and never mistakes a folder for a file", () => {
    expect(parseFileId(fileId("staged", "dir/with space.txt"))).toEqual({ source: "staged", path: "dir/with space.txt" });
    const [folder] = fileTree([entry("x/y.txt")], "unstaged");
    expect(parseFileId(folder!.id)).toBeNull();
    expect(parseFileId("nonsense")).toBeNull();
  });
});

describe("labels", () => {
  it("pick the side of the status that matters for the section", () => {
    const both = entry("f", "D", "M");
    expect(statusCode(both, "staged")).toBe("M");
    expect(statusCode(both, "unstaged")).toBe("D");
    expect(statusLabel(both, "unstaged")).toBe("Deleted");
    expect(statusLabel({ ...both, kind: "unmerged", conflict: "both-added" }, "conflict")).toBe("Both added");
  });

  it("describe tracking state", () => {
    expect(trackLabel({ ahead: 2, behind: 1 })).toBe("↑2 ↓1");
    expect(trackLabel({ ahead: 0, behind: 0 })).toBe("");
    expect(trackLabel({ ahead: 0, behind: 0, gone: true })).toBe("gone");
  });

  it("show recent times relative to now", () => {
    const now = Date.UTC(2026, 0, 10);
    expect(relativeTime(now / 1000 - 120, now)).toBe("2 minutes ago");
    expect(relativeTime(now / 1000 - 3 * 86400, now)).toBe("3 days ago");
    expect(relativeTime(0, now)).toBe("");
  });
});
