// A repository as the UI sees it, over any way to run git: the plugin runs
// it through `ctx.exec`, the tests through `child_process`.

import { cmd, GLOBAL_ARGS, inRepo } from "./commands";
import { parseBranches, parseLog, parseShow, parseStashList, parseStatusV2, type Branch, type Commit, type CommitDetails, type Stash, type Status, type StatusEntry } from "./porcelain";

export interface ExecResult {
  code: number | null;
  stdout: string;
  stderr: string;
  timedOut: boolean;
  truncated: boolean;
}

export interface RunOptions {
  stdin?: string;
  timeoutMs?: number;
  signal?: AbortSignal;
}

/** Runs `git` with these arguments in the folder the repository was opened from. */
export type GitExec = (args: readonly string[], options?: RunOptions) => Promise<ExecResult>;

export type GitErrorKind =
  | "gitMissing"
  | "notRepository"
  | "timeout"
  | "cancelled"
  | "auth"
  | "noUpstream"
  | "notFullyMerged"
  | "conflict"
  | "nothingToCommit"
  | "failed";

export class GitError extends Error {
  override readonly name = "GitError";
  constructor(
    readonly kind: GitErrorKind,
    message: string,
    readonly stderr = "",
    readonly args: readonly string[] = [],
  ) {
    super(message);
  }
}

const PATTERNS: ReadonlyArray<[RegExp, GitErrorKind]> = [
  [/not a git repository|must be run in a work tree/i, "notRepository"],
  [/could not read (Username|Password)|Authentication failed|Permission denied \(publickey|Host key verification failed|terminal prompts disabled|Device not configured|invalid credentials/i, "auth"],
  [/has no upstream branch|no upstream configured|no tracking information/i, "noUpstream"],
  [/is not fully merged/i, "notFullyMerged"],
  [/CONFLICT|fix conflicts|unmerged files|Merge conflict/i, "conflict"],
  [/nothing to commit|no changes added to commit|nothing added to commit/i, "nothingToCommit"],
];

/** The most useful line of git's error output. */
export function errorSummary(stderr: string, stdout = ""): string {
  const lines = `${stderr}\n${stdout}`
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
  const fatal = lines.find((l) => /^(fatal|error):/i.test(l));
  const line = fatal ?? lines.find((l) => !/^hint:/i.test(l)) ?? "git failed";
  return line.replace(/^(fatal|error):\s*/i, "");
}

export function classify(stderr: string, stdout = ""): GitErrorKind {
  const text = `${stderr}\n${stdout}`;
  for (const [re, kind] of PATTERNS) if (re.test(text)) return kind;
  return "failed";
}

/** Errors thrown by the exec API itself (git missing, cancelled) as `GitError`s. */
function execFailure(e: unknown, args: readonly string[]): GitError {
  if (e instanceof GitError) return e;
  const code = (e as { code?: unknown } | null)?.code;
  const message = e instanceof Error ? e.message : String(e);
  if (code === "not_found" && /not installed/i.test(message)) return new GitError("gitMissing", "Git is not installed (or not on the system PATH).", "", args);
  if (code === "cancelled") return new GitError("cancelled", "Cancelled.", "", args);
  return new GitError("failed", message, "", args);
}

/** Runs tasks with at most `n` in flight; the rest wait their turn. */
export function createLimiter(n: number): <T>(task: () => Promise<T>) => Promise<T> {
  let running = 0;
  const waiting: (() => void)[] = [];
  return async (task) => {
    if (running >= n) await new Promise<void>((resolve) => waiting.push(resolve));
    running++;
    try {
      return await task();
    } finally {
      running--;
      waiting.shift()?.();
    }
  };
}

/** At most `n` git processes at a time (the exec API allows a few per plugin). */
export function limitConcurrency(exec: GitExec, n: number): GitExec {
  const limit = createLimiter(n);
  return (args, options) => limit(() => exec(args, options));
}

export interface LogPage {
  commits: Commit[];
  hasMore: boolean;
}

export interface Snapshot {
  status: Status;
  branches: Branch[];
  stashes: Stash[];
  merging: boolean;
}

/** Which version of a file a diff shows. */
export type DiffSource = "staged" | "unstaged" | "untracked" | "conflict";

export interface DiffResult {
  text: string;
  /** Git's output went past the exec output cap. */
  truncated: boolean;
}

const NETWORK_TIMEOUT_MS = 120_000;

export class GitRepo {
  private constructor(
    private readonly exec: GitExec,
    /** The work tree's top-level folder, as git prints it. */
    readonly root: string,
  ) {}

  /** The repository containing the folder `exec` runs in. */
  static async open(exec: GitExec): Promise<GitRepo> {
    const args = [...GLOBAL_ARGS, ...cmd.toplevel()];
    let r: ExecResult;
    try {
      r = await exec(args);
    } catch (e) {
      throw execFailure(e, args);
    }
    const root = r.stdout.trim();
    if (r.code !== 0 || !root) {
      const kind = classify(r.stderr);
      throw new GitError(kind === "failed" && !root ? "notRepository" : kind, errorSummary(r.stderr) || "Not a git repository.", r.stderr, args);
    }
    return new GitRepo(exec, root);
  }

  /** Run git in the repository; non-zero exit codes outside `ok` throw. */
  async run(args: readonly string[], options: RunOptions & { ok?: readonly number[] } = {}): Promise<ExecResult> {
    const full = [...GLOBAL_ARGS, ...inRepo(this.root, args)];
    let r: ExecResult;
    try {
      r = await this.exec(full, { stdin: options.stdin, timeoutMs: options.timeoutMs, signal: options.signal });
    } catch (e) {
      throw execFailure(e, args);
    }
    if (r.timedOut) throw new GitError("timeout", `git ${args[0]} took too long and was stopped.`, r.stderr, args);
    if (r.code === null || !(options.ok ?? [0]).includes(r.code)) {
      throw new GitError(classify(r.stderr, r.stdout), errorSummary(r.stderr, r.stdout), r.stderr || r.stdout, args);
    }
    return r;
  }

  async status(untracked: boolean): Promise<Status> {
    return parseStatusV2((await this.run(cmd.status(untracked))).stdout);
  }

  async snapshot(untracked: boolean): Promise<Snapshot> {
    const [status, branches, stashes, merging] = await Promise.all([this.status(untracked), this.branches(), this.stashes(), this.isMerging()]);
    return { status, branches, stashes, merging };
  }

  /** One page of history from HEAD; empty on a branch with no commits. */
  async log(skip: number, count: number): Promise<LogPage> {
    const r = await this.run(cmd.log(skip, count + 1), { ok: [0, 128] });
    if (r.code !== 0) {
      if (/does not have any commits|unknown revision|bad revision 'HEAD'|bad default revision|ambiguous argument 'HEAD'/i.test(r.stderr)) return { commits: [], hasMore: false };
      throw new GitError(classify(r.stderr), errorSummary(r.stderr), r.stderr, ["log"]);
    }
    const commits = parseLog(r.stdout);
    return { commits: commits.slice(0, count), hasMore: commits.length > count };
  }

  async branches(): Promise<Branch[]> {
    return parseBranches((await this.run(cmd.branches())).stdout);
  }

  async stashes(): Promise<Stash[]> {
    return parseStashList((await this.run(cmd.stashList())).stdout);
  }

  async isMerging(): Promise<boolean> {
    const r = await this.run(cmd.verify("MERGE_HEAD"), { ok: [0, 1] });
    return r.code === 0;
  }

  async hasHead(): Promise<boolean> {
    const r = await this.run(cmd.verify("HEAD"), { ok: [0, 1, 128] });
    return r.code === 0;
  }

  async diff(entry: StatusEntry, source: DiffSource): Promise<DiffResult> {
    let r: ExecResult;
    if (source === "untracked") r = await this.run(cmd.diffUntracked(entry.path), { ok: [0, 1] });
    else if (source === "conflict") r = await this.run(cmd.diffConflict(entry.path));
    else if (source === "staged") r = await this.run(cmd.diffStaged(entry.origPath ? [entry.path, entry.origPath] : [entry.path]));
    else r = await this.run(cmd.diffWorktree(entry.path));
    return { text: r.stdout, truncated: r.truncated };
  }

  async showCommit(rev: string): Promise<CommitDetails | null> {
    const r = await this.run(cmd.show(rev));
    const details = parseShow(r.stdout);
    return details;
  }

  async showStash(ref: string): Promise<DiffResult> {
    const r = await this.run(cmd.stashShow(ref));
    return { text: r.stdout, truncated: r.truncated };
  }

  async stage(paths: readonly string[]): Promise<void> {
    if (paths.length) await this.run(cmd.add(paths));
  }

  async stageAll(): Promise<void> {
    await this.run(cmd.addAll());
  }

  async unstage(paths: readonly string[]): Promise<void> {
    if (paths.length) await this.run(cmd.unstage(paths, await this.hasHead()));
  }

  async unstageAll(): Promise<void> {
    await this.run(cmd.unstageAll(await this.hasHead()));
  }

  /** Throw away worktree changes to tracked files. */
  async discard(paths: readonly string[]): Promise<void> {
    if (paths.length) await this.run(cmd.restoreWorktree(paths));
  }

  /** Delete untracked files. */
  async clean(paths: readonly string[]): Promise<void> {
    if (paths.length) await this.run(cmd.clean(paths));
  }

  /** Apply a patch to the index (`cached`) or the worktree; `reverse` undoes it. Checked first, so a bad patch changes nothing. */
  async apply(patch: string, opts: { cached: boolean; reverse: boolean }): Promise<void> {
    if (!patch) throw new GitError("failed", "Nothing to apply.");
    await this.run(cmd.apply({ ...opts, check: true }), { stdin: patch });
    await this.run(cmd.apply(opts), { stdin: patch });
  }

  async resolveWith(side: "ours" | "theirs", path: string): Promise<void> {
    await this.run(cmd.checkoutConflict(side, path));
    await this.run(cmd.add([path]));
  }

  async commit(message: string, amend: boolean): Promise<void> {
    if (!message.trim() && !amend) throw new GitError("failed", "Write a commit message first.");
    await this.run(cmd.commit(amend), { stdin: message.endsWith("\n") ? message : `${message}\n` });
  }

  async lastCommitMessage(): Promise<string> {
    const r = await this.run(cmd.lastMessage(), { ok: [0, 128] });
    return r.code === 0 ? r.stdout.replace(/\n+$/, "") : "";
  }

  async abortMerge(): Promise<void> {
    await this.run(cmd.mergeAbort());
  }

  async isValidBranchName(name: string): Promise<boolean> {
    const r = await this.run(cmd.checkRefFormat(name), { ok: [0, 1, 128] });
    return r.code === 0;
  }

  /** Switch to `branch`; a remote branch gets a local tracking branch (or its existing one). */
  async checkout(branch: Branch, locals: readonly Branch[]): Promise<void> {
    if (!branch.remote) {
      await this.run(cmd.switchBranch(branch.name));
      return;
    }
    const local = branch.name.slice(branch.name.indexOf("/") + 1);
    if (locals.some((b) => !b.remote && b.name === local)) await this.run(cmd.switchBranch(local));
    else await this.run(cmd.trackRemote(branch.name, local));
  }

  async createBranch(name: string, from?: string): Promise<void> {
    await this.run(cmd.createBranch(name, from));
  }

  async deleteBranch(name: string, force: boolean): Promise<void> {
    await this.run(cmd.deleteBranch(name, force));
  }

  async checkoutDetached(rev: string): Promise<void> {
    await this.run(cmd.detach(rev));
  }

  async fetch(options: RunOptions = {}): Promise<ExecResult> {
    return this.run(cmd.fetch(), { timeoutMs: NETWORK_TIMEOUT_MS, ...options });
  }

  async pull(options: RunOptions = {}): Promise<ExecResult> {
    return this.run(cmd.pull(), { timeoutMs: NETWORK_TIMEOUT_MS, ...options });
  }

  async push(options: RunOptions = {}): Promise<ExecResult> {
    return this.run(cmd.push(), { timeoutMs: NETWORK_TIMEOUT_MS, ...options });
  }

  async pushSetUpstream(remote: string, branch: string, options: RunOptions = {}): Promise<ExecResult> {
    return this.run(cmd.pushSetUpstream(remote, branch), { timeoutMs: NETWORK_TIMEOUT_MS, ...options });
  }

  async remotes(): Promise<string[]> {
    return (await this.run(cmd.remotes())).stdout.split("\n").filter(Boolean);
  }

  async stashPush(message: string, untracked: boolean): Promise<void> {
    await this.run(cmd.stashPush(message, untracked));
  }

  async stashPop(ref: string): Promise<void> {
    await this.run(cmd.stashPop(ref));
  }

  async stashApply(ref: string): Promise<void> {
    await this.run(cmd.stashApply(ref));
  }

  async stashDrop(ref: string): Promise<void> {
    await this.run(cmd.stashDrop(ref));
  }
}
