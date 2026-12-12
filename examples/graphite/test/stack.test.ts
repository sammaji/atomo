import { describe, expect, it } from "vitest";
import type { LocalBranch, PullRequest, TrackedBranch } from "../src/gt/parse";
import { buildStacks, descendants, moveTargets } from "../src/gt/stack";
import { prStatus, stackTree } from "../src/ui/format";

const tracked = (name: string, parent: string | null, needsRestack = false): TrackedBranch => ({ name, trunk: parent === null, parent, base: parent ? `${parent}-sha` : null, needsRestack });
const local = (name: string, time: number): LocalBranch => ({ name, oid: `${name}-oid`, subject: `${name} subject`, time, upstream: null, ahead: 0, behind: 0, gone: false });
const pr = (number: number, patch: Partial<PullRequest> = {}): PullRequest => ({ number, title: "T", body: "", state: "OPEN", draft: false, review: "REVIEW_REQUIRED", url: "", base: "main", ...patch });

//   main ─ a ─ b
//        │   └ c
//        └ d
const stacks = buildStacks(
  [tracked("main", null), tracked("a", "main"), tracked("b", "a", true), tracked("c", "a"), tracked("d", "main")],
  [local("main", 1), local("a", 2), local("b", 3), local("c", 4), local("d", 5), local("loose", 6)],
  new Map([["b", pr(7)]]),
);

describe("stacks", () => {
  it("builds the tree, newest children first, with untracked branches apart", () => {
    expect(stacks.trunks).toEqual(["main"]);
    expect(stacks.nodes.get("main")?.children).toEqual(["d", "a"]);
    expect(stacks.nodes.get("a")?.children).toEqual(["c", "b"]);
    expect(stacks.nodes.get("b")?.pr?.number).toBe(7);
    expect(stacks.untracked.map((b) => b.name)).toEqual(["loose"]);
  });

  it("lists descendants and where a branch can move", () => {
    expect([...descendants(stacks, "a")].sort()).toEqual(["b", "c"]);
    expect(moveTargets(stacks, "a").sort()).toEqual(["d"]);
    expect(moveTargets(stacks, "b").sort()).toEqual(["c", "d", "main"]);
  });

  it("shows a branch whose parent is gone at the top level", () => {
    const s = buildStacks([tracked("main", null), tracked("x", "deleted")], [local("main", 1), local("x", 2)], new Map());
    expect(s.trunks).toEqual(["main", "x"]);
  });

  it("renders tree nodes with PR and restack hints", () => {
    const [main] = stackTree(stacks, "c");
    const a = main!.children!.find((n) => n.id === "a")!;
    expect(a.children!.map((n) => [n.label, n.icon, n.trailing])).toEqual([
      ["c  (current)", "check", undefined],
      ["b", "warning", "#7 In review · needs restack"],
    ]);
  });

  it("labels PR states", () => {
    expect(prStatus(pr(1, { draft: true })).label).toBe("Draft");
    expect(prStatus(pr(1, { review: "APPROVED" })).label).toBe("Approved");
    expect(prStatus(pr(1, { review: "CHANGES_REQUESTED" })).label).toBe("Changes requested");
    expect(prStatus(pr(1, { state: "MERGED" })).label).toBe("Merged");
  });
});
