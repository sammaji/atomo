// The tab's session (what the buttons and keyboard commands call) against
// real repositories with the real gt, with a scripted UI in place of dialogs.
// Skipped when gt or git is missing. Nothing here talks to GitHub.

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { DEFAULT_SETTINGS, GraphiteSession, type SessionUi } from "../src/session";
import { hasGt, nodeExec, tempRepo, type TempRepo } from "./shim";

interface Script {
  confirms: boolean[];
  prompts: (string | undefined)[];
  picks: (string | undefined)[];
  notes: { kind: string; message: string; detail?: string }[];
  asked: string[];
}

function scriptedUi(script: Script): SessionUi {
  return {
    async confirm(o) {
      script.asked.push(o.title);
      return script.confirms.shift() ?? false;
    },
    async prompt(o) {
      script.asked.push(o.title);
      return script.prompts.shift();
    },
    async pick(title, items) {
      script.asked.push(`${title} [${items.map((i) => i.id).join(",")}]`);
      return script.picks.shift();
    },
    notify: (o) => void script.notes.push(o),
    progress: (_title, task) => task(new AbortController().signal),
  };
}

const readText = (path: string) => readFile(path, "utf8");

describe.skipIf(!hasGt)("GraphiteSession", { timeout: 60_000 }, () => {
  const repos: TempRepo[] = [];
  afterEach(() => repos.splice(0).forEach((r) => r.dispose()));

  function setup() {
    const r = tempRepo();
    repos.push(r);
    const script: Script = { confirms: [], prompts: [], picks: [], notes: [], asked: [] };
    const session = new GraphiteSession(nodeExec(r.dir, r.home), readText, scriptedUi(script), DEFAULT_SETTINGS);
    return { r, script, session };
  }

  const nodes = (s: GraphiteSession) => s.state.snapshot!.stacks.nodes;

  it("fails clearly outside a repository and without gt", async () => {
    const { r, script } = setup();
    const dir = mkdtempSync(join(tmpdir(), "atomo-gt-plain-"));
    const plain = new GraphiteSession(nodeExec(dir, r.home), readText, scriptedUi(script));
    await plain.refresh();
    rmSync(dir, { recursive: true });
    expect(plain.state.failure?.kind).toBe("notRepository");

    const noGt = new GraphiteSession(nodeExec(r.dir, r.home, { gt: "gt-does-not-exist" }), readText, scriptedUi(script));
    await noGt.refresh();
    expect(noGt.state.failure?.kind).toBe("gtMissing");
  });

  it("starts on trunk, creates a stack and shows each branch against its parent", async () => {
    const { r, session } = setup();
    await session.refresh();
    expect(session.state.phase).toBe("ready");
    expect(session.state.snapshot!.stacks.trunks).toEqual(["main"]);
    expect(session.state.selection).toEqual({ type: "branch", name: "main" });

    r.write("a.txt", "a\n");
    expect(await session.create({ message: "Add a", name: "feat-a", all: true, insert: false })).toBe(true);
    r.write("b.txt", "b\n");
    session.setDraft({ message: "Add b" });
    expect(await session.create({ message: "Add b", all: true, insert: false })).toBe(true);
    expect(session.state.draft.message).toBe("");

    const head = session.state.snapshot!.tree.head!;
    expect(nodes(session).get(head)?.parent).toBe("feat-a");
    expect(nodes(session).get("feat-a")?.children).toEqual([head]);

    await session.select({ type: "branch", name: "feat-a" });
    expect(session.state.detail?.commits.map((c) => c.subject)).toEqual(["Add a"]);
    expect(session.state.detail?.diff).toContain("+a");
    expect(session.state.detail?.diff).not.toContain("b.txt");

    // Down, then up again.
    await session.down();
    expect(session.state.snapshot!.tree.head).toBe("feat-a");
    await session.up();
    expect(session.state.snapshot!.tree.head).toBe(head);
  });

  it("amends, keeping the message, and adds commits", async () => {
    const { r, session } = setup();
    await session.refresh();
    r.write("a.txt", "a\n");
    await session.create({ message: "Add a", name: "feat-a", all: true, insert: false });
    r.write("a.txt", "a2\n");
    expect(await session.modify({ message: "", all: true, newCommit: false })).toBe(true);
    expect(r.git("log", "--format=%s", "main..feat-a").trim()).toBe("Add a");
    expect(r.git("show", "feat-a:a.txt")).toBe("a2\n");

    r.write("a.txt", "a3\n");
    expect(await session.modify({ message: "More a", all: true, newCommit: true })).toBe(true);
    expect(r.git("log", "--format=%s", "main..feat-a").trim().split("\n")).toEqual(["More a", "Add a"]);

    expect(await session.modify({ message: "", all: true, newCommit: true })).toBe(false);
    expect(session.state.notice?.title).toBe("No commit message");
  });

  it("stops a restack on a conflict, then continues after it is resolved", async () => {
    const { r, session } = setup();
    await session.refresh();
    r.write("c.txt", "from a\n");
    await session.create({ message: "Add c", name: "feat-a", all: true, insert: false });
    r.write("c.txt", "from b\n");
    await session.create({ message: "Change c", name: "feat-b", all: true, insert: false });
    await session.checkout("feat-a");
    r.write("c.txt", "from a, again\n");
    await session.modify({ message: "", all: true, newCommit: false });
    expect(nodes(session).get("feat-b")?.needsRestack).toBe(true);

    await session.restack();
    const snap = session.state.snapshot!;
    expect(snap.rebasing).toBe(true);
    expect(snap.tree.changes).toEqual([{ path: "c.txt", kind: "conflict", staged: false }]);
    expect(session.state.notice?.tone).toBe("warning");
    expect(session.state.notice?.detail).toContain("Hit conflict restacking feat-b on feat-a");

    // Continue refuses while the conflict is unresolved.
    expect(await session.continue()).toBe(false);
    expect(session.state.snapshot!.rebasing).toBe(true);

    writeFileSync(join(r.dir, "c.txt"), "resolved\n");
    await session.markResolved("c.txt");
    expect(await session.continue()).toBe(true);
    expect(session.state.snapshot!.rebasing).toBe(false);
    expect(nodes(session).get("feat-b")?.needsRestack).toBe(false);
    expect(r.git("show", "feat-b:c.txt")).toBe("resolved\n");
  });

  it("moves, tracks, renames, folds and deletes branches", async () => {
    const { r, script, session } = setup();
    await session.refresh();
    r.write("a.txt", "a\n");
    await session.create({ message: "Add a", name: "feat-a", all: true, insert: false });
    r.write("b.txt", "b\n");
    await session.create({ message: "Add b", name: "feat-b", all: true, insert: false });

    // Move feat-b off feat-a, onto main (the only choice besides its own parent).
    script.picks.push("main");
    await session.move("feat-b");
    expect(script.asked.at(-1)).toBe("Move feat-b (and the branches above it) onto… [main]");
    expect(nodes(session).get("feat-b")?.parent).toBe("main");

    // A branch made with plain git shows up as untracked until tracked.
    r.git("branch", "loose", "feat-a");
    await session.refresh();
    expect(session.state.snapshot!.stacks.untracked.map((b) => b.name)).toEqual(["loose"]);
    script.picks.push("feat-a");
    await session.track("loose");
    expect(nodes(session).get("loose")?.parent).toBe("feat-a");

    // Rename the current branch.
    script.prompts.push("feat-b2");
    await session.rename();
    expect(session.state.snapshot!.tree.head).toBe("feat-b2");

    // Fold loose into feat-a.
    await session.checkout("loose");
    r.write("l.txt", "l\n");
    await session.modify({ message: "Add l", all: true, newCommit: true });
    script.confirms.push(true);
    await session.fold();
    expect(nodes(session).has("loose")).toBe(false);
    expect(r.git("show", "feat-a:l.txt")).toBe("l\n");

    // Delete feat-b2 after confirming; declining keeps it.
    script.confirms.push(false);
    await session.delete("feat-b2");
    expect(nodes(session).has("feat-b2")).toBe(true);
    script.confirms.push(true);
    await session.delete("feat-b2");
    expect(nodes(session).has("feat-b2")).toBe(false);
  });

  it("undoes the last gt command", async () => {
    const { r, script, session } = setup();
    await session.refresh();
    r.write("a.txt", "a\n");
    await session.create({ message: "Add a", name: "feat-a", all: true, insert: false });
    script.confirms.push(true);
    await session.undo();
    expect(nodes(session).has("feat-a")).toBe(false);
  });

  it("reads PR status from gt's cache", async () => {
    const { r, session } = setup();
    await session.refresh();
    r.write("a.txt", "a\n");
    await session.create({ message: "Add a", name: "feat-a", all: true, insert: false });
    const cache = join(r.dir, ".git", ".graphite_pr_info");
    const prInfos = [{ prNumber: 12, title: "Add a", body: "Why", state: "OPEN", reviewDecision: "APPROVED", url: "https://example.com/12", headRefName: "feat-a", baseRefName: "main", isDraft: false }];
    writeFileSync(cache, JSON.stringify({ ...JSON.parse(readFileSync(cache, "utf8")), prInfos }));
    await session.refresh();
    expect(session.state.snapshot!.prsKnown).toBe(true);
    expect(nodes(session).get("feat-a")?.pr).toMatchObject({ number: 12, review: "APPROVED" });
  });

  it("explains how to sign in when submitting without a Graphite login", async () => {
    const { r, script, session } = setup();
    await session.refresh();
    r.write("a.txt", "a\n");
    await session.create({ message: "Add a", name: "feat-a", all: true, insert: false });
    expect(await session.submit({ stack: true, draft: false, updateOnly: false })).toBe(false);
    expect(session.state.notice?.detail).toContain("gt auth --token");
    expect(script.notes.at(-1)?.kind).toBe("error");
  });
});
