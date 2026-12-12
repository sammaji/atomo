// Argument lists for every git call the plugin makes. Git runs without a
// shell, so these are passed verbatim. Paths always follow `--`, and
// commands that take paths start with `--literal-pathspecs` so `*`, `?` or
// `:(…)` in a file name is never read as a pattern. (It is not global:
// `git stash --include-untracked` stops stashing untracked files with it.)

import { BRANCH_FORMAT, LOG_FORMAT, SHOW_FORMAT, STASH_FORMAT } from "./porcelain";

/**
 * Options in front of every command: plain output whatever the user's config
 * says, no pager, no optional lock (a refresh must not block the user's own
 * git), and a failing editor so nothing waits for one that can't open.
 */
export const GLOBAL_ARGS: readonly string[] = [
  "--no-pager",
  "--no-optional-locks",
  "-c",
  "color.ui=false",
  "-c",
  "core.quotepath=false",
  "-c",
  "core.editor=false",
  "-c",
  "advice.detachedHead=false",
];

/** Run in the repository at `root` (the folder the tab was opened on may be inside it). */
export function inRepo(root: string, args: readonly string[]): string[] {
  return ["-C", root, ...args];
}

/** A command whose pathspecs are file names, never patterns. */
const literal = (...args: string[]) => ["--literal-pathspecs", ...args];

export const cmd = {
  toplevel: () => ["rev-parse", "--show-toplevel"],
  gitDir: () => ["rev-parse", "--absolute-git-dir"],
  verify: (ref: string) => ["rev-parse", "--verify", "--quiet", "--end-of-options", ref],
  status: (untracked: boolean) => ["status", "--porcelain=v2", "-z", "--branch", "--show-stash", `--untracked-files=${untracked ? "all" : "no"}`],
  log: (skip: number, count: number) => ["log", "--topo-order", `--format=${LOG_FORMAT}`, `--max-count=${count}`, `--skip=${skip}`, "HEAD", "--"],
  branches: () => ["for-each-ref", `--format=${BRANCH_FORMAT}`, "--sort=-committerdate", "refs/heads", "refs/remotes"],
  stashList: () => ["stash", "list", `--format=${STASH_FORMAT}`],
  show: (rev: string) => ["show", "--no-ext-diff", "--no-color", "--patch", "--find-renames", "--diff-merges=first-parent", `--format=${SHOW_FORMAT}`, "--end-of-options", rev, "--"],
  stashShow: (ref: string) => ["stash", "show", "--no-ext-diff", "--no-color", "--patch", "--include-untracked", ref],

  diffWorktree: (path: string) => literal("diff", "--no-ext-diff", "--no-color", "--", path),
  /** A conflicted file against our side, conflict markers and all (the default combined diff is hard to read). */
  diffConflict: (path: string) => literal("diff", "--ours", "--no-ext-diff", "--no-color", "--", path),
  diffStaged: (paths: readonly string[]) => literal("diff", "--cached", "--no-ext-diff", "--no-color", "--find-renames", "--", ...paths),
  /** An untracked file as an addition; exits 1 when there is a difference. Git maps `/dev/null` on Windows too. */
  diffUntracked: (path: string) => ["diff", "--no-index", "--no-ext-diff", "--no-color", "--", "/dev/null", path],

  add: (paths: readonly string[]) => literal("add", "--all", "--", ...paths),
  addAll: () => ["add", "--all"],
  /** Record that untracked files will be added, so parts of them can be staged. */
  intentToAdd: (paths: readonly string[]) => literal("add", "--intent-to-add", "--", ...paths),
  /** Unstage; with no commit yet there is no HEAD to restore from. */
  unstage: (paths: readonly string[], hasHead: boolean) => (hasHead ? literal("restore", "--staged", "--", ...paths) : literal("rm", "--cached", "--quiet", "-r", "--", ...paths)),
  unstageAll: (hasHead: boolean) => (hasHead ? ["reset", "--quiet"] : ["rm", "--cached", "--quiet", "-r", "."]),
  restoreWorktree: (paths: readonly string[]) => literal("restore", "--worktree", "--", ...paths),
  clean: (paths: readonly string[]) => literal("clean", "--force", "--", ...paths),
  /** Read a patch from stdin. */
  apply: (opts: { cached: boolean; reverse: boolean; check?: boolean }) => ["apply", ...(opts.cached ? ["--cached"] : []), ...(opts.reverse ? ["--reverse"] : []), ...(opts.check ? ["--check"] : []), "--whitespace=nowarn", "-"],
  checkoutConflict: (side: "ours" | "theirs", path: string) => literal("checkout", `--${side}`, "--", path),

  /** The message comes from stdin. */
  commit: (amend: boolean) => ["commit", "--file=-", "--cleanup=strip", ...(amend ? ["--amend"] : [])],
  lastMessage: () => ["log", "-1", "--format=%B", "HEAD", "--"],
  mergeAbort: () => ["merge", "--abort"],

  checkRefFormat: (name: string) => ["check-ref-format", "--branch", name],
  switchBranch: (name: string) => ["switch", "--no-guess", "--end-of-options", name],
  /** A local branch tracking `remote` (`origin/topic` → `topic`). */
  trackRemote: (remote: string, local: string) => ["switch", "--create", local, "--track", "--end-of-options", remote],
  createBranch: (name: string, from?: string) => ["switch", "--create", name, ...(from ? ["--end-of-options", from] : [])],
  deleteBranch: (name: string, force: boolean) => ["branch", force ? "-D" : "-d", "--end-of-options", name],
  detach: (rev: string) => ["switch", "--detach", "--end-of-options", rev],

  fetch: () => ["fetch", "--prune", "--all"],
  pull: () => ["pull", "--no-edit"],
  push: () => ["push"],
  pushSetUpstream: (remote: string, branch: string) => ["push", "--set-upstream", "--end-of-options", remote, branch],
  remotes: () => ["remote"],

  stashPush: (message: string, untracked: boolean) => ["stash", "push", ...(untracked ? ["--include-untracked"] : []), ...(message ? ["--message", message] : [])],
  stashPop: (ref: string) => ["stash", "pop", ref],
  stashApply: (ref: string) => ["stash", "apply", ref],
  stashDrop: (ref: string) => ["stash", "drop", ref],
} as const;
