import { describe, expect, it } from "vitest";
import { graphRows } from "../src/git/graph";
import { groupStatus, parseBranches, parseLog, parseShow, parseStashList, parseStatusV2 } from "../src/git/porcelain";

const Z = "\0";
const H = "1111111111111111111111111111111111111111";
const I = "2222222222222222222222222222222222222222";

describe("parseStatusV2", () => {
  const out = [
    "# branch.oid 0123456789abcdef0123456789abcdef01234567",
    "# branch.head main",
    "# branch.upstream origin/main",
    "# branch.ab +2 -3",
    "# stash 4",
    `1 .M N... 100644 100644 100644 ${H} ${H} src/with space.ts`,
    `1 A. N... 000000 100644 100644 ${H} ${I} new.txt`,
    `1 MD N... 100644 100644 000000 ${H} ${I} both.txt`,
    `2 R. N... 100644 100644 100644 ${H} ${H} R100 renamed to.txt`,
    "old name.txt",
    `2 C. N... 100644 100644 100644 ${H} ${H} C75 copy.txt`,
    "orig.txt",
    `u UU N... 100644 100644 100644 100644 ${H} ${I} ${H} conflict.txt`,
    `u DU N... 100644 000000 100644 100644 ${H} ${I} ${H} gone-here.txt`,
    `1 .M S.M. 160000 160000 160000 ${H} ${H} vendor/lib`,
    "? untracked dir/file.txt",
    "! ignored.log",
    "",
  ].join(Z);

  const status = parseStatusV2(out);

  it("reads the branch headers", () => {
    expect(status.branch).toEqual({ oid: "0123456789abcdef0123456789abcdef01234567", head: "main", upstream: "origin/main", ahead: 2, behind: 3 });
    expect(status.stashCount).toBe(4);
  });

  it("keeps spaces in paths and reads XY codes", () => {
    expect(status.entries[0]).toEqual({ kind: "ordinary", path: "src/with space.ts", index: ".", worktree: "M", submodule: false });
    expect(status.entries[2]).toMatchObject({ path: "both.txt", index: "M", worktree: "D" });
  });

  it("pairs renames and copies with their source (the next -z record)", () => {
    expect(status.entries[3]).toMatchObject({ kind: "rename", path: "renamed to.txt", origPath: "old name.txt", score: 100, index: "R" });
    expect(status.entries[4]).toMatchObject({ kind: "copy", path: "copy.txt", origPath: "orig.txt", score: 75, index: "C" });
    expect(status.entries[5]!.path).toBe("conflict.txt");
  });

  it("marks conflicts with their kind", () => {
    expect(status.entries[5]).toMatchObject({ kind: "unmerged", conflict: "both-modified" });
    expect(status.entries[6]).toMatchObject({ kind: "unmerged", conflict: "deleted-by-us", path: "gone-here.txt" });
  });

  it("flags submodules, untracked and ignored files", () => {
    expect(status.entries[7]).toMatchObject({ path: "vendor/lib", submodule: true });
    expect(status.entries[8]).toMatchObject({ kind: "untracked", path: "untracked dir/file.txt" });
    expect(status.entries[9]).toMatchObject({ kind: "ignored", path: "ignored.log" });
  });

  it("reads an unborn, detached or upstream-less branch", () => {
    expect(parseStatusV2(`# branch.oid (initial)${Z}# branch.head main${Z}`).branch).toEqual({ oid: null, head: "main", upstream: null, ahead: 0, behind: 0 });
    expect(parseStatusV2(`# branch.oid ${H}${Z}# branch.head (detached)${Z}`).branch.head).toBeNull();
    expect(parseStatusV2("").entries).toEqual([]);
  });

  it("groups files into sections, a partly staged file in both", () => {
    const g = groupStatus(status.entries);
    expect(g.conflicts.map((e) => e.path)).toEqual(["conflict.txt", "gone-here.txt"]);
    expect(g.staged.map((e) => e.path)).toEqual(["both.txt", "copy.txt", "new.txt", "renamed to.txt"]);
    expect(g.unstaged.map((e) => e.path)).toEqual(["both.txt", "src/with space.ts", "vendor/lib"]);
    expect(g.untracked.map((e) => e.path)).toEqual(["untracked dir/file.txt"]);
  });

  it("survives garbage", () => {
    expect(parseStatusV2(`1 .M${Z}2${Z}u${Z}x y z${Z}`).entries).toEqual([]);
  });
});

describe("parseLog", () => {
  const rec = (hash: string, parents: string, refs: string, subject: string) => [hash, hash.slice(0, 7), parents, "Ada Lovelace", "ada@example.com", "1700000000", refs, subject].join(Z) + "\x1e";
  it("reads commits, parents, decorations and subjects with odd characters", () => {
    const out = rec("a".repeat(40), "b".repeat(40), "HEAD -> main, origin/main, tag: v1", "Fix: a, b & c") + "\n" + rec("b".repeat(40), "", "", "Initial ✨") + "\n";
    const commits = parseLog(out);
    expect(commits).toHaveLength(2);
    expect(commits[0]).toEqual({ hash: "a".repeat(40), shortHash: "aaaaaaa", parents: ["b".repeat(40)], author: "Ada Lovelace", email: "ada@example.com", time: 1700000000, refs: ["HEAD -> main", "origin/main", "tag: v1"], subject: "Fix: a, b & c" });
    expect(commits[1]!.parents).toEqual([]);
    expect(commits[1]!.subject).toBe("Initial ✨");
  });
  it("reads merges", () => {
    expect(parseLog(rec("c".repeat(40), `${"a".repeat(40)} ${"b".repeat(40)}`, "", "Merge"))[0]!.parents).toHaveLength(2);
  });
  it("is empty for empty output", () => {
    expect(parseLog("")).toEqual([]);
  });
});

describe("parseShow", () => {
  it("splits the header from the patch", () => {
    const out = [H, I, "Ada", "ada@example.com", "1700000000", "Bob", "1700000100", "Subject\n\nBody line\n", "\ndiff --git a/x b/x\n"].join(Z);
    expect(parseShow(out)).toEqual({ hash: H, parents: [I], author: "Ada", email: "ada@example.com", authorTime: 1700000000, committer: "Bob", committerTime: 1700000100, message: "Subject\n\nBody line", diff: "diff --git a/x b/x\n" });
    expect(parseShow("nonsense")).toBeNull();
  });
});

describe("parseBranches", () => {
  const line = (...f: string[]) => f.join(Z);
  const out = [
    line("refs/heads/main", "main", "abc1234", "origin/main", "ahead 1, behind 2", "*", "1700000000", "", "Tip of main"),
    line("refs/heads/topic", "topic", "def5678", "origin/topic", "gone", " ", "1690000000", "", "WIP"),
    line("refs/heads/local", "local", "aaa0000", "", "", " ", "1680000000", "", ""),
    line("refs/remotes/origin/HEAD", "origin", "abc1234", "", "", " ", "1700000000", "refs/remotes/origin/main", "Tip of main"),
    line("refs/remotes/origin/main", "origin/main", "abc1234", "", "", " ", "1700000000", "", "Tip of main"),
    "",
  ].join("\n");
  const branches = parseBranches(out);

  it("reads local and remote branches, skipping symbolic refs", () => {
    expect(branches.map((b) => b.name)).toEqual(["main", "topic", "local", "origin/main"]);
    expect(branches[3]!.remote).toBe(true);
  });
  it("reads the current branch and its tracking state", () => {
    expect(branches[0]).toMatchObject({ current: true, upstream: "origin/main", ahead: 1, behind: 2, gone: false, subject: "Tip of main" });
    expect(branches[1]).toMatchObject({ current: false, gone: true, ahead: 0, behind: 0 });
    expect(branches[2]).toMatchObject({ upstream: null });
  });
});

describe("parseStashList", () => {
  it("reads stash entries", () => {
    const out = [`stash@{0}${Z}${H}${Z}1700000000${Z}On main: wip`, `stash@{1}${Z}${I}${Z}1690000000${Z}WIP on topic: abc Fix`, "garbage"].join("\n");
    expect(parseStashList(out)).toEqual([
      { ref: "stash@{0}", index: 0, hash: H, time: 1700000000, message: "On main: wip" },
      { ref: "stash@{1}", index: 1, hash: I, time: 1690000000, message: "WIP on topic: abc Fix" },
    ]);
  });
});

describe("graphRows", () => {
  it("draws a straight line for linear history", () => {
    expect(graphRows([{ hash: "c", parents: ["b"] }, { hash: "b", parents: ["a"] }, { hash: "a", parents: [] }])).toEqual(["●", "●", "●"]);
  });
  it("opens a lane for a merged branch and closes it at the fork point", () => {
    const rows = graphRows([
      { hash: "m", parents: ["b", "x"] },
      { hash: "x", parents: ["a"] },
      { hash: "b", parents: ["a"] },
      { hash: "a", parents: [] },
    ]);
    expect(rows).toEqual(["◆", "│●", "●│", "●╯"]);
  });
  it("caps the number of lanes", () => {
    const commits = [{ hash: "m", parents: ["p0", "p1", "p2", "p3", "p4"] }, ...["p1", "p2", "p3", "p4"].map((h) => ({ hash: h, parents: [] }))];
    const rows = graphRows(commits, 3);
    expect(rows.every((r) => [...r].length <= 3)).toBe(true);
  });
});
