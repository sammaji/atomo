// The tab's session (what the buttons, DiffView events and keyboard commands
// call) against real repositories, with a scripted UI in place of dialogs.

import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { parseUnifiedDiff } from "../../../packages/ui/src/atomo/diff/parse";
import { DEFAULT_SETTINGS, GitSession, type SessionUi } from "../src/session";
import { git, hasGit, nodeExec, tempRepo, type TempRepo } from "./shim";

interface Script {
  confirms: boolean[];
  prompts: (string | undefined)[];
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
    notify: (o) => void script.notes.push(o),
    progress: (_title, task) => task(new AbortController().signal),
  };
}

/** Line indices of DiffView's parse for the lines whose text matches. */
function lineIndices(diff: string, hunk: number, match: (line: string) => boolean): number[] {
  const h = parseUnifiedDiff(diff)[0]!.hunks[hunk]!;
  return h.lines.flatMap((l, i) => ((l.kind === "add" || l.kind === "del") && match(l.text) ? [i] : []));
}

describe.skipIf(!hasGit)("GitSession", () => {
  const repos: TempRepo[] = [];
  afterEach(() => repos.splice(0).forEach((r) => r.dispose()));

  function setup(settings = DEFAULT_SETTINGS) {
    const r = tempRepo();
    repos.push(r);
    const script: Script = { confirms: [], prompts: [], notes: [], asked: [] };
    const session = new GitSession(nodeExec(r.dir, r.home), scriptedUi(script), settings);
    return { r, script, session };
  }

  it("shows a failure for a folder that is not a repository", async () => {
    const dir = mkdtempSync(join(tmpdir(), "atomo-git-plain-"));
    const { r, script } = setup();
    const session = new GitSession(nodeExec(dir, r.home), scriptedUi(script));
    await session.refresh();
    expect(session.state.phase).toBe("failed");
    expect(session.state.failure?.kind).toBe("notRepository");
  });

  it("stages lines picked in the diff, commits with a message, and amends", async () => {
    const { r, session } = setup();
    r.write("f.txt", "one\ntwo\nthree\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "base");
    r.write("f.txt", "one\nTWO\nthree\nfour\n");
    await session.refresh();
    expect(session.state.groups.unstaged.map((e) => e.path)).toEqual(["f.txt"]);

    await session.select({ type: "file", source: "unstaged", path: "f.txt" });
    const diff = session.state.diff!.shown.text;
    // Stage just "+four", the way DiffView reports a line action.
    await session.diffAction({ action: "stage", hunk: 0, lines: lineIndices(diff, 0, (t) => t === "four") });
    expect(r.git("show", ":f.txt")).toBe("one\ntwo\nthree\nfour\n");
    // The selection stays on the file's unstaged part.
    expect(session.state.selection).toEqual({ type: "file", source: "unstaged", path: "f.txt" });

    await session.select({ type: "file", source: "staged", path: "f.txt" });
    expect(session.state.diff!.shown.text).toContain("+four");

    session.setMessage({ summary: "Add four", body: "Second paragraph." });
    expect(await session.commit()).toBe(true);
    expect(r.git("log", "-1", "--format=%B")).toBe("Add four\n\nSecond paragraph.\n\n");
    expect(session.state.message).toEqual({ summary: "", body: "", amend: false });

    await session.setAmend(true);
    expect(session.state.message.summary).toBe("Add four");
    session.setMessage({ summary: "Add four (amended)" });
    await session.commit();
    expect(r.git("log", "--format=%s")).toBe("Add four (amended)\nbase\n");
  });

  it("refuses to commit without a summary or staged changes", async () => {
    const { r, session } = setup();
    r.write("a.txt", "a\n");
    await session.refresh();
    expect(await session.commit()).toBe(false);
    expect(session.state.notice?.title).toBe("Nothing to commit yet");
    session.setMessage({ summary: "x" });
    expect(await session.commit()).toBe(false);
    expect(session.state.notice?.title).toBe("Nothing staged");
  });

  it("stages a hunk of an untracked file, and unstages and discards hunks", async () => {
    const { r, script, session } = setup();
    r.write("base.txt", Array.from({ length: 12 }, (_, i) => `${i}`).join("\n") + "\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "base");
    r.write("new.txt", "fresh\nlines\n");
    await session.refresh();
    await session.select({ type: "file", source: "untracked", path: "new.txt" });
    const untrackedDiff = session.state.diff!.shown.text;
    await session.diffAction({ action: "stage", hunk: 0, lines: lineIndices(untrackedDiff, 0, (t) => t === "fresh") });
    expect(r.git("show", ":new.txt")).toBe("fresh\n");

    r.write("base.txt", "zero\n" + Array.from({ length: 12 }, (_, i) => `${i}`).join("\n") + "\nlast\n");
    await session.refresh();
    await session.select({ type: "file", source: "unstaged", path: "base.txt" });
    expect(parseUnifiedDiff(session.state.diff!.shown.text)[0]!.hunks).toHaveLength(2);
    await session.diffAction({ action: "stage", hunk: 1 });
    await session.select({ type: "file", source: "staged", path: "base.txt" });
    await session.diffAction({ action: "unstage", hunk: 0 });
    expect(r.git("diff", "--cached", "--name-only")).toBe("new.txt\n");

    // Discard asks first; declining changes nothing.
    await session.select({ type: "file", source: "unstaged", path: "base.txt" });
    script.confirms.push(false, true);
    await session.diffAction({ action: "discard", hunk: 0 });
    expect(readFileSync(join(r.dir, "base.txt"), "utf8").startsWith("zero\n")).toBe(true);
    await session.diffAction({ action: "discard", hunk: 0 });
    expect(readFileSync(join(r.dir, "base.txt"), "utf8").startsWith("0\n")).toBe(true);
    expect(script.asked).toEqual(["Discard these changes?", "Discard these changes?"]);
  });

  it("skips confirmations when the setting is off", async () => {
    const { r, script, session } = setup({ ...DEFAULT_SETTINGS, confirmDestructive: false });
    r.write("a.txt", "a\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "base");
    r.write("junk.txt", "x\n");
    await session.refresh();
    await session.discard(session.state.groups.untracked[0]!, "untracked");
    expect(session.state.groups.untracked).toEqual([]);
    expect(script.asked).toEqual([]);
  });

  it("creates, switches and force-deletes branches through prompts", async () => {
    const { r, script, session } = setup();
    r.write("a.txt", "a\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "base");
    await session.refresh();
    script.prompts.push("bad..name", "topic");
    await session.createBranch();
    expect(session.state.notice?.title).toBe("Invalid branch name");
    await session.createBranch();
    expect(session.state.snapshot!.status.branch.head).toBe("topic");
    r.write("b.txt", "b\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "on topic");
    await session.refresh();
    await session.checkout("refs/heads/main");
    expect(session.state.snapshot!.status.branch.head).toBe("main");

    script.confirms.push(true, true);
    await session.deleteBranch("refs/heads/topic");
    expect(script.asked).toEqual(["New Branch", "New Branch", "Delete branch “topic”?", "“topic” is not fully merged"]);
    expect(session.state.snapshot!.branches.map((b) => b.name)).toEqual(["main"]);
  });

  it("stashes and drops through the session", async () => {
    const { r, script, session } = setup();
    r.write("a.txt", "a\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "base");
    r.write("a.txt", "b\n");
    await session.refresh();
    script.prompts.push("wip");
    await session.stashPush();
    expect(session.state.snapshot!.stashes.map((s) => s.message)).toEqual(["On main: wip"]);
    await session.select({ type: "stash", ref: "stash@{0}" });
    expect(session.state.diff!.shown.text).toContain("+b");
    script.confirms.push(true);
    await session.stashDrop("stash@{0}");
    expect(session.state.snapshot!.stashes).toEqual([]);
    expect(session.state.selection).toBeNull();
  });

  it("publishes a branch without an upstream after asking, and reports results", async () => {
    const { r, script, session } = setup();
    const remote = mkdtempSync(join(tmpdir(), "atomo-git-remote-"));
    git(remote, r.home, "init", "--quiet", "--bare");
    r.write("a.txt", "a\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "base");
    r.git("remote", "add", "origin", remote);
    await session.refresh();
    script.confirms.push(true);
    expect(await session.push()).toBe(true);
    expect(script.asked).toEqual(["Publish “main”?"]);
    expect(session.state.snapshot!.status.branch.upstream).toBe("origin/main");
    expect(script.notes.at(-1)).toMatchObject({ kind: "success", message: "Published main" });
    expect(await session.fetch()).toBe(true);
  });

  it("pages commits, shows commit details and cuts huge diffs", async () => {
    const { r, session } = setup({ ...DEFAULT_SETTINGS, commitsPerPage: 10, maxDiffLines: 300 });
    for (let i = 0; i < 12; i++) {
      r.write("n.txt", `${i}\n`);
      r.git("add", "-A");
      r.git("commit", "-qm", `c${i}`);
    }
    r.write("big.txt", Array.from({ length: 2000 }, (_, i) => `line ${i}`).join("\n") + "\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "big");
    await session.refresh();
    expect(session.state.commits).toHaveLength(10);
    expect(session.state.hasMoreCommits).toBe(true);
    await session.loadMoreCommits();
    expect(session.state.commits).toHaveLength(13);
    expect(session.state.graph.every((g) => g === "●")).toBe(true);

    await session.select({ type: "commit", hash: session.state.commits[0]!.hash });
    const d = session.state.diff!;
    expect(d.details?.message).toBe("big");
    expect(d.shown.truncated).toBe(true);
    expect(d.shown.shownLines).toBeLessThanOrEqual(300);
    session.showMore();
    expect(session.state.diff!.shown.shownLines).toBeGreaterThan(300);
  });
});
