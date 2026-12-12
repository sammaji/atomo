import { describe, expect, it } from "vitest";
import { cmd, GLOBAL_ARGS, inRepo } from "../src/git/commands";
import { classify, errorSummary, GitError, GitRepo, limitConcurrency, type ExecResult, type GitExec } from "../src/git/repo";

const ok = (stdout = ""): ExecResult => ({ code: 0, stdout, stderr: "", timedOut: false, truncated: false });

describe("command builders", () => {
  it("always ask for plain, machine-readable, prompt-free output", () => {
    expect(GLOBAL_ARGS).toEqual(expect.arrayContaining(["--no-pager", "--no-optional-locks", "color.ui=false", "core.quotepath=false", "core.editor=false"]));
    // `-c` always pairs with a value.
    GLOBAL_ARGS.forEach((a, i) => a === "-c" && expect(GLOBAL_ARGS[i + 1]).toMatch(/^[a-zA-Z.]+=/));
  });

  it("put paths after `--`, verbatim, even when they look like options or patterns", () => {
    const paths = ["-rf", "*.txt", "a b/c\"d", ":(glob)x"];
    for (const args of [cmd.add(paths), cmd.unstage(paths, true), cmd.unstage(paths, false), cmd.restoreWorktree(paths), cmd.clean(paths), cmd.diffStaged(paths)]) {
      expect(args[0]).toBe("--literal-pathspecs");
      const dash = args.indexOf("--");
      expect(dash).toBeGreaterThan(0);
      expect(args.slice(dash + 1)).toEqual(paths);
    }
    expect(cmd.diffWorktree("-x").slice(-2)).toEqual(["--", "-x"]);
    expect(cmd.diffUntracked("-x").slice(-3)).toEqual(["--", "/dev/null", "-x"]);
  });

  it("end options before refs and branch names", () => {
    for (const args of [cmd.switchBranch("-evil"), cmd.deleteBranch("-evil", false), cmd.detach("-evil"), cmd.verify("-evil"), cmd.show("-evil")]) {
      const end = args.indexOf("--end-of-options");
      expect(end).toBeGreaterThan(0);
      expect(args[end + 1]).toBe("-evil");
    }
    expect(cmd.trackRemote("origin/topic", "topic")).toEqual(["switch", "--create", "topic", "--track", "--end-of-options", "origin/topic"]);
    expect(cmd.pushSetUpstream("origin", "main")).toEqual(["push", "--set-upstream", "--end-of-options", "origin", "main"]);
  });

  it("read messages and patches from stdin, never from arguments", () => {
    expect(cmd.commit(false)).toEqual(["commit", "--file=-", "--cleanup=strip"]);
    expect(cmd.commit(true)).toContain("--amend");
    expect(cmd.apply({ cached: true, reverse: true })).toEqual(["apply", "--cached", "--reverse", "--whitespace=nowarn", "-"]);
    expect(cmd.apply({ cached: false, reverse: false, check: true })).toEqual(["apply", "--check", "--whitespace=nowarn", "-"]);
  });

  it("use porcelain formats", () => {
    expect(cmd.status(true)).toEqual(["status", "--porcelain=v2", "-z", "--branch", "--show-stash", "--untracked-files=all"]);
    expect(cmd.status(false)).toContain("--untracked-files=no");
    expect(cmd.log(100, 51)).toEqual(expect.arrayContaining(["--skip=100", "--max-count=51", "--topo-order"]));
    expect(cmd.unstageAll(false)).toEqual(["rm", "--cached", "--quiet", "-r", "."]);
  });

  it("run in the repository root", () => {
    expect(inRepo("/r", ["status"])).toEqual(["-C", "/r", "status"]);
  });
});

describe("errors", () => {
  it("classify git's messages", () => {
    expect(classify("fatal: not a git repository (or any of the parent directories): .git")).toBe("notRepository");
    expect(classify("fatal: could not read Username for 'https://github.com': Device not configured")).toBe("auth");
    expect(classify("git@github.com: Permission denied (publickey).")).toBe("auth");
    expect(classify("fatal: The current branch topic has no upstream branch.")).toBe("noUpstream");
    expect(classify("error: The branch 'x' is not fully merged.")).toBe("notFullyMerged");
    expect(classify("", "CONFLICT (content): Merge conflict in a.txt")).toBe("conflict");
    expect(classify("", "nothing to commit, working tree clean")).toBe("nothingToCommit");
    expect(classify("fatal: something else")).toBe("failed");
  });

  it("summarise the fatal line without hints", () => {
    expect(errorSummary("hint: try this\nfatal: bad thing\nhint: more")).toBe("bad thing");
    expect(errorSummary("", "On branch main\nnothing to commit")).toBe("On branch main");
    expect(errorSummary("")).toBe("git failed");
  });
});

describe("GitRepo over a fake exec", () => {
  it("opens at the top level and prefixes every call", async () => {
    const calls: string[][] = [];
    const exec: GitExec = async (args) => {
      calls.push([...args]);
      return ok(args.includes("--show-toplevel") ? "/repo\n" : "");
    };
    const repo = await GitRepo.open(exec);
    expect(repo.root).toBe("/repo");
    await repo.stage(["a.txt"]);
    expect(calls[1]).toEqual([...GLOBAL_ARGS, "-C", "/repo", "--literal-pathspecs", "add", "--all", "--", "a.txt"]);
  });

  it("reports a missing git, a non-repository, timeouts and cancellation", async () => {
    const missing: GitExec = () => Promise.reject(Object.assign(new Error("`git` is not installed"), { code: "not_found" }));
    await expect(GitRepo.open(missing)).rejects.toMatchObject({ kind: "gitMissing" });
    const outside: GitExec = async () => ({ code: 128, stdout: "", stderr: "fatal: not a git repository (or any of the parent directories): .git\n", timedOut: false, truncated: false });
    await expect(GitRepo.open(outside)).rejects.toMatchObject({ kind: "notRepository", message: "not a git repository (or any of the parent directories): .git" });

    let mode: "timeout" | "cancel" = "timeout";
    const exec: GitExec = async (args) => {
      if (args.includes("--show-toplevel")) return ok("/repo\n");
      if (mode === "cancel") throw Object.assign(new Error("cancelled"), { code: "cancelled" });
      return { code: null, stdout: "", stderr: "", timedOut: true, truncated: false };
    };
    const repo = await GitRepo.open(exec);
    await expect(repo.fetch()).rejects.toMatchObject({ kind: "timeout" });
    mode = "cancel";
    await expect(repo.push()).rejects.toBeInstanceOf(GitError);
    await expect(repo.push()).rejects.toMatchObject({ kind: "cancelled" });
  });

  it("gives network calls a long timeout and passes the abort signal", async () => {
    const seen: { timeoutMs?: number; signal?: AbortSignal }[] = [];
    const exec: GitExec = async (args, o) => {
      if (args.includes("--show-toplevel")) return ok("/repo\n");
      seen.push({ timeoutMs: o?.timeoutMs, signal: o?.signal });
      return ok();
    };
    const repo = await GitRepo.open(exec);
    const ac = new AbortController();
    await repo.pull({ signal: ac.signal });
    await repo.push({ timeoutMs: 5000 });
    expect(seen[0]).toEqual({ timeoutMs: 120_000, signal: ac.signal });
    expect(seen[1]!.timeoutMs).toBe(5000);
  });
});

describe("limitConcurrency", () => {
  it("never runs more than n at once", async () => {
    let running = 0;
    let peak = 0;
    const exec: GitExec = async () => {
      running++;
      peak = Math.max(peak, running);
      await new Promise((r) => setTimeout(r, 5));
      running--;
      return ok();
    };
    const limited = limitConcurrency(exec, 2);
    await Promise.all(Array.from({ length: 7 }, () => limited([])));
    expect(peak).toBe(2);
  });
});
