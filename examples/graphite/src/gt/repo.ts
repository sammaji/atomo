// A Graphite repository as the UI sees it, over any way to run programs: the
// plugin runs gt and git through `ctx.exec`, the tests through `child_process`.

import { git, gitIn, gt, gtIn } from "./commands";
import { parseBranches, parseLog, parsePrInfo, parseState, parseStatus, type Change, type Commit, type PullRequest, type WorkTree } from "./parse";
import { buildStacks, type Stacks } from "./stack";

export interface ExecResult {
  code: number | null;
  stdout: string;
  stderr: string;
  timedOut: boolean;
  truncated: boolean;
}

export interface RunOptions {
  timeoutMs?: number;
  signal?: AbortSignal;
}

export type Program = "gt" | "git";

/** Runs `program` with these arguments in the folder the repository was opened from. */
export type Exec = (program: Program, args: readonly string[], options?: RunOptions) => Promise<ExecResult>;

/** Reads a file by absolute path (the plugin goes through the VFS, so it may be refused). */
export type ReadFile = (path: string) => Promise<string>;

export type GraphiteErrorKind = "gtMissing" | "gitMissing" | "notRepository" | "auth" | "conflict" | "timeout" | "cancelled" | "failed";

export class GraphiteError extends Error {
  override readonly name = "GraphiteError";
  constructor(
    readonly kind: GraphiteErrorKind,
    message: string,
    readonly output = "",
  ) {
    super(message);
  }
}

const PATTERNS: ReadonlyArray<[RegExp, GraphiteErrorKind]> = [
  [/not a git repository|must be run in a work tree/i, "notRepository"],
  [/authenticate your Graphite CLI|gt auth|Authentication failed|could not read (Username|Password)|Permission denied \(publickey|terminal prompts disabled/i, "auth"],
  [/Hit conflict|conflict is not yet resolved|Unmerged files|CONFLICT/, "conflict"],
];

export function classify(output: string): GraphiteErrorKind {
  for (const [re, kind] of PATTERNS) if (re.test(output)) return kind;
  return "failed";
}

/** Output without ANSI colours and without gt's `tip:` paragraphs. */
export function plainOutput(text: string): string {
  return text
    .replace(/\x1b\[[0-9;]*m/g, "")
    .split(/\n\s*\n/)
    .filter((para) => !/^\s*tip:/i.test(para))
    .join("\n\n")
    .trim();
}

/** The most useful line of gt's or git's output for an error message. */
export function errorSummary(output: string): string {
  const lines = plainOutput(output)
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
  const pick = lines.find((l) => /^ERROR:/.test(l)) ?? lines.find((l) => /^(fatal|error):/i.test(l)) ?? lines.find((l) => /Hit conflict|not yet resolved/.test(l)) ?? lines.find((l) => !/^hint:/i.test(l));
  return (pick ?? "The command failed.").replace(/^(ERROR|fatal|error):\s*/i, "");
}

/** Errors thrown by the exec API itself (program missing, cancelled). */
function execFailure(e: unknown, program: Program): GraphiteError {
  if (e instanceof GraphiteError) return e;
  const code = (e as { code?: unknown } | null)?.code;
  const message = e instanceof Error ? e.message : String(e);
  if (code === "not_found" && /not installed/i.test(message)) {
    return program === "gt" ? new GraphiteError("gtMissing", "The Graphite CLI (gt) is not installed, or not on the system PATH.") : new GraphiteError("gitMissing", "Git is not installed, or not on the system PATH.");
  }
  if (code === "cancelled") return new GraphiteError("cancelled", "Cancelled.");
  return new GraphiteError("failed", message);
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

export interface Snapshot {
  stacks: Stacks;
  tree: WorkTree;
  /** A gt command stopped on a rebase conflict (`gt continue` or `gt abort` next). */
  rebasing: boolean;
  /** gt's PR cache could be read. */
  prsKnown: boolean;
}

const MAX_BRANCH_COMMITS = 200;

export class GraphiteRepo {
  private constructor(
    private readonly exec: Exec,
    private readonly readFile: ReadFile,
    /** The work tree's top-level folder. */
    readonly root: string,
    /** The shared git directory, where gt keeps its PR cache. */
    private readonly commonDir: string,
  ) {}

  /** The repository containing the folder `exec` runs in. */
  static async open(exec: Exec, readFile: ReadFile): Promise<GraphiteRepo> {
    const run = async (args: readonly string[]) => {
      let r: ExecResult;
      try {
        r = await exec("git", [...gitIn(".", args)]);
      } catch (e) {
        throw execFailure(e, "git");
      }
      const out = r.stdout.trim();
      if (r.code !== 0 || !out) {
        const kind = classify(r.stderr);
        throw new GraphiteError(kind === "failed" ? "notRepository" : kind, errorSummary(r.stderr) || "Not a git repository.", r.stderr);
      }
      return out;
    };
    const [root, commonDir] = await Promise.all([run(git.toplevel()), run(git.commonDir())]);
    return new GraphiteRepo(exec, readFile, root, commonDir);
  }

  /** Run a program in the repository; exit codes outside `ok` throw. */
  async run(program: Program, args: readonly string[], options: RunOptions & { ok?: readonly number[] } = {}): Promise<ExecResult> {
    const full = program === "gt" ? gtIn(this.root, args) : gitIn(this.root, args);
    let r: ExecResult;
    try {
      r = await this.exec(program, full, { timeoutMs: options.timeoutMs, signal: options.signal });
    } catch (e) {
      throw execFailure(e, program);
    }
    if (r.timedOut) throw new GraphiteError("timeout", `${program} ${args[0]} took too long and was stopped.`, r.stderr);
    if (r.code === null || !(options.ok ?? [0]).includes(r.code)) {
      // gt prints its errors on stdout.
      const output = `${r.stderr}\n${r.stdout}`;
      throw new GraphiteError(classify(output), errorSummary(output), plainOutput(output));
    }
    return r;
  }

  gt(args: readonly string[], options?: RunOptions): Promise<ExecResult> {
    return this.run("gt", args, options);
  }

  async snapshot(): Promise<Snapshot> {
    const [state, branches, status, rebase, prs] = await Promise.all([
      this.run("gt", gt.state()),
      this.run("git", git.branches()),
      this.run("git", git.status()),
      this.run("git", git.rebaseHead(), { ok: [0, 1, 128] }),
      this.prs(),
    ]);
    const tree = parseStatus(status.stdout);
    return {
      stacks: buildStacks(parseState(state.stdout), parseBranches(branches.stdout), prs ?? new Map()),
      tree,
      // git leaves REBASE_HEAD behind after a rebase finishes; while one is stopped, HEAD is detached.
      rebasing: rebase.code === 0 && tree.head === null,
      prsKnown: prs !== null,
    };
  }

  /** The PRs gt last fetched (it refreshes them on sync, submit and log); null if the cache can't be read. */
  private async prs(): Promise<Map<string, PullRequest> | null> {
    try {
      return parsePrInfo(await this.readFile(`${this.commonDir}/.graphite_pr_info`));
    } catch {
      return null;
    }
  }

  /** The commits from `base` to `tip` (the whole history up to a limit when there is no base). */
  async commits(base: string | null, tip: string): Promise<Commit[]> {
    return parseLog((await this.run("git", git.log(base, tip, MAX_BRANCH_COMMITS))).stdout);
  }

  async diff(base: string, tip: string): Promise<ExecResult> {
    return this.run("git", git.diffRange(base, tip));
  }

  async fileDiff(change: Change, hasHead: boolean): Promise<ExecResult> {
    return change.kind === "untracked" ? this.run("git", git.diffUntracked(change.path), { ok: [0, 1] }) : this.run("git", git.diffFile(change.path, hasHead));
  }

  async lastMessage(): Promise<string> {
    const r = await this.run("git", git.lastMessage(), { ok: [0, 128] });
    return r.code === 0 ? r.stdout.replace(/\n+$/, "") : "";
  }

  async markResolved(path: string): Promise<void> {
    await this.run("git", git.add(path));
  }
}
