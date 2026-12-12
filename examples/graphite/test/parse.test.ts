import { describe, expect, it } from "vitest";
import { parseBranches, parseLog, parsePrInfo, parseState, parseStatus } from "../src/gt/parse";
import { errorSummary, classify, plainOutput } from "../src/gt/repo";

describe("parseState", () => {
  it("reads trunks, parents, bases and restack flags", () => {
    const text = JSON.stringify({
      main: { trunk: true },
      a: { trunk: false, needs_restack: false, parents: [{ ref: "main", sha: "111" }] },
      b: { trunk: false, needs_restack: true, parents: [{ ref: "a", sha: "222" }] },
    });
    expect(parseState(text)).toEqual([
      { name: "main", trunk: true, parent: null, base: null, needsRestack: false },
      { name: "a", trunk: false, parent: "main", base: "111", needsRestack: false },
      { name: "b", trunk: false, parent: "a", base: "222", needsRestack: true },
    ]);
  });

  it("skips a notice printed before the JSON", () => {
    expect(parseState('Graphite has not been initialized\n\n{\n  "main": { "trunk": true }\n}\n')).toHaveLength(1);
  });

  it("fails without JSON", () => {
    expect(() => parseState("ERROR: nope")).toThrow();
  });
});

describe("parsePrInfo", () => {
  it("maps PRs by head branch and normalises their state", () => {
    const prs = parsePrInfo(
      JSON.stringify({
        prInfos: [
          { prNumber: 2, title: "Kernel", body: "Body", state: "OPEN", reviewDecision: "APPROVED", url: "https://x/2", headRefName: "feat", baseRefName: "main", isDraft: false },
          { prNumber: 3, title: "Old", state: "MERGED", headRefName: "old", reviewDecision: null },
          { title: "no number", headRefName: "bad" },
        ],
      }),
    );
    expect(prs.get("feat")).toEqual({ number: 2, title: "Kernel", body: "Body", state: "OPEN", draft: false, review: "APPROVED", url: "https://x/2", base: "main" });
    expect(prs.get("old")?.state).toBe("MERGED");
    expect(prs.has("bad")).toBe(false);
  });

  it("is empty for a cache without PRs", () => {
    expect(parsePrInfo('{"prInfos":[]}').size).toBe(0);
    expect(parsePrInfo("{}").size).toBe(0);
  });
});

describe("git parsers", () => {
  it("parses for-each-ref with tracking counts", () => {
    const [a, b] = parseBranches(["a\0abc\0Add a\x00100\0origin/a\0ahead 2, behind 1", "b\0def\0Add b\x00200\0origin/b\0gone"].join("\n") + "\n");
    expect(a).toEqual({ name: "a", oid: "abc", subject: "Add a", time: 100, upstream: "origin/a", ahead: 2, behind: 1, gone: false });
    expect(b?.gone).toBe(true);
  });

  it("parses log records", () => {
    expect(parseLog("h1\0s1\0First\0Ann\x00100\x1e\nh2\0s2\0Second\0Bob\x00200\x1e\n")).toEqual([
      { hash: "h1", shortHash: "s1", subject: "First", author: "Ann", time: 100 },
      { hash: "h2", shortHash: "s2", subject: "Second", author: "Bob", time: 200 },
    ]);
  });

  it("parses status v2: branch, changes, renames, conflicts and untracked files", () => {
    const text = [
      "# branch.oid abc",
      "# branch.head feat",
      "1 M. N... 100644 100644 100644 aaa bbb staged.txt",
      "1 .M N... 100644 100644 100644 aaa bbb dir/with space.txt",
      "2 R. N... 100644 100644 100644 aaa bbb R100 new.txt",
      "old.txt",
      "u UU N... 100644 100644 100644 100644 aaa bbb ccc both.txt",
      "? fresh.txt",
      "",
    ].join("\0");
    expect(parseStatus(text)).toEqual({
      head: "feat",
      oid: "abc",
      changes: [
        { path: "staged.txt", kind: "changed", staged: true },
        { path: "dir/with space.txt", kind: "changed", staged: false },
        { path: "new.txt", kind: "changed", staged: true },
        { path: "both.txt", kind: "conflict", staged: false },
        { path: "fresh.txt", kind: "untracked", staged: false },
      ],
    });
  });

  it("reads a detached HEAD and a repository without commits", () => {
    expect(parseStatus("# branch.oid (initial)\0# branch.head (detached)\0")).toEqual({ head: null, oid: null, changes: [] });
  });
});

describe("errors", () => {
  it("picks gt's ERROR line", () => {
    expect(errorSummary("\ntip: something\n\nERROR: Could not find branch nope. \n")).toBe("Could not find branch nope.");
  });

  it("picks the conflict line from a restack", () => {
    const out = "feat-b does not need to be restacked on main.\nHit conflict restacking feat-c on feat-b.\n\nUnmerged files:\nc\n";
    expect(errorSummary(out)).toBe("Hit conflict restacking feat-c on feat-b.");
    expect(classify(out)).toBe("conflict");
  });

  it("recognises a missing login", () => {
    expect(classify("ERROR: Please authenticate your Graphite CLI by visiting https://app.graphite.com/activate")).toBe("auth");
  });

  it("drops tip paragraphs and colours", () => {
    expect(plainOutput("\x1b[33mDone\x1b[m\n\ntip: use gt undo\nto undo [runner.undo ●○○]\n\nBye")).toBe("Done\n\nBye");
  });
});
