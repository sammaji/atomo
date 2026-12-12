// Argument lists for every gt and git call the plugin makes. Programs run
// without a shell, so these are passed verbatim. gt always runs with
// `--no-interactive` (it has no terminal, so a prompt would fail) and
// `--cwd <top level>`; reads use `--quiet` so tips don't pollute the output.
// Values go in `--option=value` form so one starting with `-` is never read
// as a flag; branch names given to git follow `--end-of-options`.

import { BRANCH_FORMAT, LOG_FORMAT } from "./parse";

/** Options in front of every git command: plain output, no pager, no optional lock. */
export const GIT_ARGS: readonly string[] = ["--no-pager", "--no-optional-locks", "-c", "color.ui=false", "-c", "core.quotepath=false"];

/** gt in the repository at `root`, never prompting. */
export function gtIn(root: string, args: readonly string[]): string[] {
  return [...args, "--no-interactive", "--cwd", root];
}

export function gitIn(root: string, args: readonly string[]): string[] {
  return [...GIT_ARGS, "-C", root, ...args];
}

export interface CreateOptions {
  message: string;
  /** Branch name; gt derives one from the message when empty. */
  name?: string;
  /** Stage every change (untracked files included) first. */
  all: boolean;
  /** Insert between the current branch and its child. */
  insert: boolean;
}

export interface ModifyOptions {
  /** The commit message (for an amend, the current one if unchanged: gt can't open an editor). */
  message: string;
  all: boolean;
  /** A new commit instead of amending. */
  newCommit: boolean;
}

export interface SubmitOptions {
  /** The branch to submit with its downstack (default: the current branch). */
  branch?: string;
  /** Include descendants too. */
  stack: boolean;
  draft: boolean;
  updateOnly: boolean;
}

export const git = {
  toplevel: () => ["rev-parse", "--show-toplevel"],
  commonDir: () => ["rev-parse", "--path-format=absolute", "--git-common-dir"],
  /** Set when a rebase stops on a conflict (and left behind after it finishes). */
  rebaseHead: () => ["rev-parse", "--verify", "--quiet", "REBASE_HEAD"],
  status: () => ["status", "--porcelain=v2", "-z", "--branch", "--untracked-files=all"],
  branches: () => ["for-each-ref", `--format=${BRANCH_FORMAT}`, "refs/heads"],
  /** The commits on a branch: from its base (the parent's tip it was stacked on) to its tip. */
  log: (base: string | null, tip: string, max: number) => ["log", `--format=${LOG_FORMAT}`, `--max-count=${max}`, "--end-of-options", base ? `${base}..${tip}` : tip, "--"],
  /** What a branch changes relative to its base, as its PR shows it. */
  diffRange: (base: string, tip: string) => ["diff", "--no-ext-diff", "--no-color", "--find-renames", "--end-of-options", base, tip, "--"],
  /** A working-tree file against HEAD (staged and unstaged changes together). */
  diffFile: (path: string, hasHead: boolean) => ["--literal-pathspecs", "diff", "--no-ext-diff", "--no-color", ...(hasHead ? ["HEAD"] : ["--cached"]), "--", path],
  /** An untracked file as an addition; exits 1 when there is a difference. */
  diffUntracked: (path: string) => ["diff", "--no-index", "--no-ext-diff", "--no-color", "--", "/dev/null", path],
  lastMessage: () => ["log", "-1", "--format=%B", "HEAD", "--"],
  add: (path: string) => ["--literal-pathspecs", "add", "--", path],
} as const;

export const gt = {
  /** Tracked branches, their parents and whether they need a restack, as JSON. */
  state: () => ["state", "--quiet"],
  checkout: (branch: string) => ["checkout", branch],
  up: () => ["up"],
  down: () => ["down"],
  create: (o: CreateOptions) => ["create", "--no-ai", ...(o.all ? ["--all"] : []), ...(o.insert ? ["--insert"] : []), ...(o.message ? [`--message=${o.message}`] : []), ...(o.name ? [o.name] : [])],
  modify: (o: ModifyOptions) => ["modify", ...(o.all ? ["--all"] : []), ...(o.newCommit ? ["--commit"] : []), `--message=${o.message}`],
  restack: (branch?: string) => ["restack", ...(branch ? [`--branch=${branch}`] : [])],
  move: (source: string, onto: string) => ["move", `--source=${source}`, `--onto=${onto}`],
  track: (branch: string, parent: string) => ["track", `--parent=${parent}`, branch],
  /** Renames the current branch. */
  rename: (name: string, force: boolean) => ["rename", ...(force ? ["--force"] : []), name],
  /** Folds the current branch into its parent. */
  fold: (keep: boolean) => ["fold", ...(keep ? ["--keep"] : [])],
  /** Squashes the current branch into one commit, keeping its message. */
  squash: () => ["squash", "--no-edit"],
  delete: (branch: string) => ["delete", "--force", branch],
  submit: (o: SubmitOptions) => ["submit", "--no-edit", "--no-ai", o.stack ? "--stack" : "--no-stack", ...(o.draft ? ["--draft"] : []), ...(o.updateOnly ? ["--update-only"] : []), ...(o.branch ? [`--branch=${o.branch}`] : [])],
  sync: (deleteMerged: boolean) => ["sync", ...(deleteMerged ? ["--delete-all"] : [])],
  continue: () => ["continue"],
  abort: () => ["abort", "--force"],
  undo: () => ["undo", "--force"],
  /** Opens the branch's pull request in the browser. */
  pr: (branch: string) => ["pr", branch],
} as const;
