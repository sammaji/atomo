// End to end: the plugin's git layer, unchanged, driving real git in
// throwaway repositories through an exec shim shaped like `ctx.exec.run`.

import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { buildPatch, filePatch, parsePatch } from "../src/git/patch";
import { groupStatus } from "../src/git/porcelain";
import { GitRepo } from "../src/git/repo";
import { git, hasGit, makeHome, nodeExec, tempRepo, type TempRepo } from "./shim";

describe.skipIf(!hasGit)("git layer against real repositories", () => {
  const repos: TempRepo[] = [];
  const make = (init = true) => {
    const r = tempRepo(init);
    repos.push(r);
    return r;
  };
  afterEach(() => repos.splice(0).forEach((r) => r.dispose()));
  const open = (r: TempRepo, sub = "") => GitRepo.open(nodeExec(join(r.dir, sub), r.home));

  it("refuses a folder outside any repository", async () => {
    const r = make(false);
    await expect(open(r)).rejects.toMatchObject({ kind: "notRepository" });
  });

  it("handles a repository with no commits", async () => {
    const r = make();
    r.write("a.txt", "hello\n");
    const repo = await open(r);
    const snap = await repo.snapshot(true);
    expect(snap.status.branch).toMatchObject({ oid: null, head: "main" });
    expect(groupStatus(snap.status.entries).untracked.map((e) => e.path)).toEqual(["a.txt"]);
    expect(await repo.log(0, 10)).toEqual({ commits: [], hasMore: false });
    expect(snap.branches).toEqual([]);

    await repo.stage(["a.txt"]);
    expect(groupStatus((await repo.status(true)).entries).staged.map((e) => e.path)).toEqual(["a.txt"]);
    // No HEAD to restore from: unstaging still works.
    await repo.unstage(["a.txt"]);
    expect(groupStatus((await repo.status(true)).entries).untracked).toHaveLength(1);
    await repo.stageAll();
    await repo.unstageAll();
    expect(groupStatus((await repo.status(true)).entries).staged).toHaveLength(0);

    await repo.stageAll();
    await repo.commit("First commit\n\nWith a body.", false);
    const log = await repo.log(0, 10);
    expect(log.commits.map((c) => c.subject)).toEqual(["First commit"]);
    expect(await repo.lastCommitMessage()).toBe("First commit\n\nWith a body.");
  });

  it("opens from a subfolder at the top level, and handles awkward file names", async () => {
    const r = make();
    r.write("sub/dir/x.txt", "x\n");
    r.write("-dash.txt", "d\n");
    r.write("star*.txt", "s\n");
    r.write("spa ce/ü.txt", "u\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "init");
    const repo = await open(r, "sub/dir");
    expect(repo.root.endsWith(r.dir.split("/").pop()!)).toBe(true);

    r.write("-dash.txt", "d2\n");
    r.write("star*.txt", "s2\n");
    r.write("starX.txt", "not tracked\n");
    r.write("spa ce/ü.txt", "u2\n");
    const groups = groupStatus((await repo.status(true)).entries);
    expect(groups.unstaged.map((e) => e.path).sort()).toEqual(["-dash.txt", "spa ce/ü.txt", "star*.txt"]);
    await repo.stage(["-dash.txt", "star*.txt", "spa ce/ü.txt"]);
    const after = groupStatus((await repo.status(true)).entries);
    expect(after.staged.map((e) => e.path).sort()).toEqual(["-dash.txt", "spa ce/ü.txt", "star*.txt"]);
    // `star*.txt` was taken literally: the untracked look-alike stays untracked.
    expect(after.untracked.map((e) => e.path)).toEqual(["starX.txt"]);
    const diff = await repo.diff(after.staged.find((e) => e.path === "spa ce/ü.txt")!, "staged");
    expect(parsePatch(diff.text)[0]!.path).toBe("spa ce/ü.txt");
  });

  it("stages, unstages and discards single hunks and lines", async () => {
    const r = make();
    const base = Array.from({ length: 20 }, (_, i) => `line ${i + 1}`).join("\n") + "\n";
    r.write("f.txt", base);
    r.git("add", "-A");
    r.git("commit", "-qm", "base");
    r.write("f.txt", base.replace("line 2\n", "line TWO\n").replace("line 18\n", "line 18\nextra\n"));
    const repo = await open(r);
    const entry = groupStatus((await repo.status(true)).entries).unstaged[0]!;

    const [file] = parsePatch((await repo.diff(entry, "unstaged")).text);
    expect(file!.hunks).toHaveLength(2);
    // Stage hunk 2 only.
    await repo.apply(buildPatch(file!, 1, "all", "forward"), { cached: true, reverse: false });
    const groups = groupStatus((await repo.status(true)).entries);
    expect(groups.staged).toHaveLength(1);
    expect(groups.unstaged).toHaveLength(1);
    const [staged] = parsePatch((await repo.diff(groups.staged[0]!, "staged")).text);
    expect(staged!.hunks).toHaveLength(1);
    expect(staged!.hunks[0]!.lines.some((l) => l.raw === "+extra")).toBe(true);

    // Unstage it again (reverse onto the index).
    await repo.apply(buildPatch(staged!, 0, "all", "reverse"), { cached: true, reverse: true });
    expect(groupStatus((await repo.status(true)).entries).staged).toHaveLength(0);

    // Discard just the "+line TWO" line in the worktree; "-line 2" goes back.
    const [again] = parsePatch((await repo.diff(entry, "unstaged")).text);
    const h0 = again!.hunks[0]!;
    await repo.apply(
      buildPatch(again!, 0, h0.lines.flatMap((l, i) => (l.kind !== "context" ? [i] : [])), "reverse"),
      { cached: false, reverse: true },
    );
    const text = readFileSync(join(r.dir, "f.txt"), "utf8");
    expect(text).toContain("line 1\nline 2\nline 3\n");
    expect(text).toContain("extra\n");

    // A bad patch is refused before anything changes.
    await expect(repo.apply(filePatch(file!), { cached: true, reverse: true })).rejects.toMatchObject({ kind: "failed" });
  });

  it("unstages some lines of a staged deletion", async () => {
    const r = make();
    r.write("gone.txt", "a\nb\nc\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "base");
    r.git("rm", "-q", "gone.txt");
    const repo = await open(r);
    const entry = groupStatus((await repo.status(true)).entries).staged[0]!;
    const [file] = parsePatch((await repo.diff(entry, "staged")).text);
    await repo.apply(buildPatch(file!, 0, [1], "reverse"), { cached: true, reverse: true });
    expect(r.git("show", ":gone.txt")).toBe("b\n");
  });

  it("shows untracked and binary files", async () => {
    const r = make();
    r.write("keep.txt", "k\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "base");
    r.write("new.txt", "brand\nnew\n");
    writeFileSync(join(r.dir, "img.bin"), Buffer.from([0, 1, 2, 3, 0, 255]));
    const repo = await open(r);
    const groups = groupStatus((await repo.status(true)).entries);
    const untracked = await repo.diff(groups.untracked.find((e) => e.path === "new.txt")!, "untracked");
    expect(parsePatch(untracked.text)[0]!.hunks[0]!.lines.map((l) => l.raw)).toEqual(["+brand", "+new"]);
    const bin = await repo.diff(groups.untracked.find((e) => e.path === "img.bin")!, "untracked");
    expect(parsePatch(bin.text)[0]!.binary).toBe(true);
    expect((await repo.status(false)).entries.filter((e) => e.kind === "untracked")).toEqual([]);

    await repo.clean(["new.txt"]);
    expect(groupStatus((await repo.status(true)).entries).untracked.map((e) => e.path)).toEqual(["img.bin"]);
  });

  it("detects renames, amends, and discards a file", async () => {
    const r = make();
    r.write("old.txt", "same content\nfor rename detection\n");
    r.write("mod.txt", "1\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "base");
    r.git("mv", "old.txt", "new.txt");
    r.write("mod.txt", "2\n");
    const repo = await open(r);
    const status = await repo.status(true);
    expect(status.entries.find((e) => e.kind === "rename")).toMatchObject({ path: "new.txt", origPath: "old.txt" });
    const rename = groupStatus(status.entries).staged[0]!;
    expect((await repo.diff(rename, "staged")).text).toContain("rename from old.txt");
    await repo.unstage([rename.path, rename.origPath!]);
    expect((await repo.status(true)).entries.some((e) => e.kind === "rename")).toBe(false);

    await repo.discard(["mod.txt"]);
    expect(readFileSync(join(r.dir, "mod.txt"), "utf8")).toBe("1\n");

    await expect(repo.commit("", false)).rejects.toThrow(/message/);
    await repo.commit("Amended subject", true);
    expect((await repo.log(0, 5)).commits.map((c) => c.subject)).toEqual(["Amended subject"]);
  });

  it("creates, checks out and deletes branches, and detaches HEAD", async () => {
    const r = make();
    r.write("a.txt", "a\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "one");
    const repo = await open(r);
    expect(await repo.isValidBranchName("feature/x")).toBe(true);
    expect(await repo.isValidBranchName("bad..name")).toBe(false);
    await repo.createBranch("feature/x");
    r.write("b.txt", "b\n");
    await repo.stageAll();
    await repo.commit("two", false);
    let branches = await repo.branches();
    expect(branches.find((b) => b.current)?.name).toBe("feature/x");

    await repo.checkout(branches.find((b) => b.name === "main")!, branches);
    await expect(repo.deleteBranch("feature/x", false)).rejects.toMatchObject({ kind: "notFullyMerged" });
    await repo.deleteBranch("feature/x", true);
    branches = await repo.branches();
    expect(branches.map((b) => b.name)).toEqual(["main"]);

    const [head] = (await repo.log(0, 1)).commits;
    await repo.checkoutDetached(head!.hash);
    expect((await repo.status(true)).branch.head).toBeNull();
    const details = await repo.showCommit(head!.hash);
    expect(details).toMatchObject({ hash: head!.hash, message: "one", author: "Test User" });
    expect(parsePatch(details!.diff).map((f) => f.path)).toEqual(["a.txt"]);
  });

  it("pages through history", async () => {
    const r = make();
    for (let i = 0; i < 7; i++) {
      r.write("n.txt", `${i}\n`);
      r.git("add", "-A");
      r.git("commit", "-qm", `c${i}`);
    }
    const repo = await open(r);
    const p1 = await repo.log(0, 3);
    const p3 = await repo.log(6, 3);
    expect(p1.commits.map((c) => c.subject)).toEqual(["c6", "c5", "c4"]);
    expect(p1.hasMore).toBe(true);
    expect(p3.commits.map((c) => c.subject)).toEqual(["c0"]);
    expect(p3.hasMore).toBe(false);
  });

  it("pushes, pops, applies and drops stashes", async () => {
    const r = make();
    r.write("a.txt", "a\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "one");
    const repo = await open(r);
    r.write("a.txt", "changed\n");
    r.write("u.txt", "untracked\n");
    await repo.stashPush("my work", true);
    let snap = await repo.snapshot(true);
    expect(snap.status.entries).toEqual([]);
    expect(snap.stashes.map((s) => s.message)).toEqual(["On main: my work"]);
    expect(snap.status.stashCount).toBe(1);
    expect((await repo.showStash("stash@{0}")).text).toContain("+changed");

    await repo.stashApply("stash@{0}");
    expect(groupStatus((await repo.status(true)).entries).unstaged.map((e) => e.path)).toEqual(["a.txt"]);
    await repo.discard(["a.txt"]);
    await repo.clean(["u.txt"]);
    await repo.stashPop("stash@{0}");
    snap = await repo.snapshot(true);
    expect(snap.stashes).toEqual([]);
    expect(readFileSync(join(r.dir, "u.txt"), "utf8")).toBe("untracked\n");

    await repo.stashPush("", false);
    await repo.stashDrop("stash@{0}");
    expect(await repo.stashes()).toEqual([]);
  });

  it("marks merge conflicts and resolves or aborts them", async () => {
    const r = make();
    r.write("c.txt", "base\n");
    r.git("add", "-A");
    r.git("commit", "-qm", "base");
    r.git("switch", "-qc", "other");
    r.write("c.txt", "theirs\n");
    r.git("commit", "-qam", "theirs");
    r.git("switch", "-q", "main");
    r.write("c.txt", "ours\n");
    r.git("commit", "-qam", "ours");
    expect(() => r.git("merge", "other")).toThrow();
    const repo = await open(r);
    let snap = await repo.snapshot(true);
    expect(snap.merging).toBe(true);
    expect(groupStatus(snap.status.entries).conflicts).toMatchObject([{ path: "c.txt", conflict: "both-modified" }]);

    await repo.resolveWith("theirs", "c.txt");
    snap = await repo.snapshot(true);
    expect(groupStatus(snap.status.entries).conflicts).toEqual([]);
    expect(readFileSync(join(r.dir, "c.txt"), "utf8")).toBe("theirs\n");
    await repo.abortMerge();
    snap = await repo.snapshot(true);
    expect(snap.merging).toBe(false);
    expect(readFileSync(join(r.dir, "c.txt"), "utf8")).toBe("ours\n");
  });

  it("fetches, pulls and pushes against a remote, setting an upstream when missing", async () => {
    const home = makeHome();
    const remote = mkdtempSync(join(tmpdir(), "atomo-git-remote-"));
    git(remote, home, "init", "--quiet", "--bare");
    const a = make();
    a.write("a.txt", "a\n");
    a.git("add", "-A");
    a.git("commit", "-qm", "one");
    a.git("remote", "add", "origin", remote);
    const repoA = await open(a);
    await expect(repoA.push()).rejects.toMatchObject({ kind: "noUpstream" });
    expect(await repoA.remotes()).toEqual(["origin"]);
    await repoA.pushSetUpstream("origin", "main");
    expect((await repoA.status(true)).branch.upstream).toBe("origin/main");

    const b = make(false);
    mkdirSync(join(b.dir, "clone"));
    git(join(b.dir, "clone"), b.home, "clone", "--quiet", remote, ".");
    const repoB = await GitRepo.open(nodeExec(join(b.dir, "clone"), b.home));
    a.write("a.txt", "a2\n");
    await repoA.stageAll();
    await repoA.commit("two", false);
    expect((await repoA.status(true)).branch.ahead).toBe(1);
    await repoA.push();
    await repoB.fetch();
    expect((await repoB.status(true)).branch.behind).toBe(1);
    const branches = await repoB.branches();
    expect(branches.find((x) => x.name === "main")).toMatchObject({ upstream: "origin/main", behind: 1 });
    await repoB.pull();
    expect((await repoB.log(0, 1)).commits[0]!.subject).toBe("two");
  });
});
