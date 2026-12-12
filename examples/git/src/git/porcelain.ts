// Parsers for git's machine-readable output. Each matches the exact format
// its command builder in `commands.ts` asks for; none of them reads output
// meant for humans.

/** One side of a status code (`X` or `Y` of porcelain v2); `.` means unchanged. */
export type StatusCode = "." | "M" | "T" | "A" | "D" | "R" | "C" | "U" | "?" | "!";

export type ConflictKind = "both-deleted" | "added-by-us" | "deleted-by-them" | "added-by-them" | "deleted-by-us" | "both-added" | "both-modified";

export interface StatusEntry {
  kind: "ordinary" | "rename" | "copy" | "unmerged" | "untracked" | "ignored";
  path: string;
  /** The source of a rename or copy. */
  origPath?: string;
  index: StatusCode;
  worktree: StatusCode;
  conflict?: ConflictKind;
  submodule: boolean;
  /** Similarity of a rename or copy, 0–100. */
  score?: number;
}

export interface BranchStatus {
  /** null on a branch with no commits yet. */
  oid: string | null;
  /** null when HEAD is detached. */
  head: string | null;
  upstream: string | null;
  ahead: number;
  behind: number;
}

export interface Status {
  branch: BranchStatus;
  entries: StatusEntry[];
  stashCount: number;
}

const CONFLICTS: Record<string, ConflictKind> = {
  DD: "both-deleted",
  AU: "added-by-us",
  UD: "deleted-by-them",
  UA: "added-by-them",
  DU: "deleted-by-us",
  AA: "both-added",
  UU: "both-modified",
};

function code(c: string | undefined): StatusCode {
  return c && ".MTADRCU?!".includes(c) ? (c as StatusCode) : ".";
}

/** The rest of `line` after `n` space-separated fields (paths may contain spaces). */
function afterFields(line: string, n: number): { fields: string[]; rest: string } | null {
  const fields: string[] = [];
  let at = 0;
  for (let i = 0; i < n; i++) {
    const space = line.indexOf(" ", at);
    if (space < 0) return null;
    fields.push(line.slice(at, space));
    at = space + 1;
  }
  return { fields, rest: line.slice(at) };
}

/** `git status --porcelain=v2 -z --branch --show-stash`. */
export function parseStatusV2(out: string): Status {
  const branch: BranchStatus = { oid: null, head: null, upstream: null, ahead: 0, behind: 0 };
  const entries: StatusEntry[] = [];
  let stashCount = 0;
  const records = out.split("\0");
  for (let i = 0; i < records.length; i++) {
    const rec = records[i]!;
    if (rec === "") continue;
    const type = rec[0];
    if (type === "#") {
      const [key, ...rest] = rec.slice(2).split(" ");
      const value = rest.join(" ");
      if (key === "branch.oid") branch.oid = value === "(initial)" ? null : value;
      else if (key === "branch.head") branch.head = value === "(detached)" ? null : value;
      else if (key === "branch.upstream") branch.upstream = value;
      else if (key === "branch.ab") {
        const m = /^\+(\d+) -(\d+)$/.exec(value);
        if (m) {
          branch.ahead = Number(m[1]);
          branch.behind = Number(m[2]);
        }
      } else if (key === "stash") stashCount = Number(value) || 0;
      continue;
    }
    if (type === "?" || type === "!") {
      entries.push({ kind: type === "?" ? "untracked" : "ignored", path: rec.slice(2), index: type, worktree: type, submodule: false });
      continue;
    }
    if (type === "1") {
      const p = afterFields(rec, 8);
      if (!p) continue;
      const xy = p.fields[1]!;
      entries.push({ kind: "ordinary", path: p.rest, index: code(xy[0]), worktree: code(xy[1]), submodule: p.fields[2]![0] === "S" });
      continue;
    }
    if (type === "2") {
      const p = afterFields(rec, 9);
      if (!p) continue;
      const xy = p.fields[1]!;
      const score = p.fields[8]!;
      // With -z the original path is the next record.
      const origPath = records[++i] ?? "";
      entries.push({
        kind: score.startsWith("C") ? "copy" : "rename",
        path: p.rest,
        origPath,
        index: code(xy[0]),
        worktree: code(xy[1]),
        submodule: p.fields[2]![0] === "S",
        score: Number(score.slice(1)) || 0,
      });
      continue;
    }
    if (type === "u") {
      const p = afterFields(rec, 10);
      if (!p) continue;
      const xy = p.fields[1]!;
      entries.push({ kind: "unmerged", path: p.rest, index: code(xy[0]), worktree: code(xy[1]), conflict: CONFLICTS[xy] ?? "both-modified", submodule: p.fields[2]![0] === "S" });
    }
  }
  return { branch, entries, stashCount };
}

export interface FileGroups {
  conflicts: StatusEntry[];
  staged: StatusEntry[];
  unstaged: StatusEntry[];
  untracked: StatusEntry[];
}

/** Split entries into the sections a git UI shows; a file changed in both index and worktree is in both. */
export function groupStatus(entries: readonly StatusEntry[]): FileGroups {
  const groups: FileGroups = { conflicts: [], staged: [], unstaged: [], untracked: [] };
  for (const e of entries) {
    if (e.kind === "unmerged") groups.conflicts.push(e);
    else if (e.kind === "untracked") groups.untracked.push(e);
    else if (e.kind === "ignored") continue;
    else {
      if (e.index !== ".") groups.staged.push(e);
      if (e.worktree !== ".") groups.unstaged.push(e);
    }
  }
  const byPath = (a: StatusEntry, b: StatusEntry) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0);
  for (const list of Object.values(groups)) list.sort(byPath);
  return groups;
}

// ---------------------------------------------------------------------------

export interface Commit {
  hash: string;
  shortHash: string;
  parents: string[];
  author: string;
  email: string;
  /** Seconds since the epoch. */
  time: number;
  /** Decorations (`HEAD -> main, origin/main, tag: v1`). */
  refs: string[];
  subject: string;
}

/** Field and record separators of `LOG_FORMAT`. */
export const LOG_FORMAT = "%H%x00%h%x00%P%x00%an%x00%ae%x00%at%x00%D%x00%s%x1e";

/** `git log --format=<LOG_FORMAT>`. */
export function parseLog(out: string): Commit[] {
  const commits: Commit[] = [];
  for (const raw of out.split("\x1e")) {
    const rec = raw.replace(/^\n+/, "");
    if (!rec) continue;
    const f = rec.split("\0");
    if (f.length < 8) continue;
    commits.push({
      hash: f[0]!,
      shortHash: f[1]!,
      parents: f[2] ? f[2].split(" ").filter(Boolean) : [],
      author: f[3]!,
      email: f[4]!,
      time: Number(f[5]) || 0,
      refs: f[6] ? f[6].split(", ").filter(Boolean) : [],
      subject: f.slice(7).join("\0"),
    });
  }
  return commits;
}

export interface CommitDetails {
  hash: string;
  parents: string[];
  author: string;
  email: string;
  authorTime: number;
  committer: string;
  committerTime: number;
  message: string;
  /** The patch that follows the header. */
  diff: string;
}

export const SHOW_FORMAT = "%H%x00%P%x00%an%x00%ae%x00%at%x00%cn%x00%ct%x00%B%x00";

/** `git show --format=<SHOW_FORMAT> --patch …`: a NUL-separated header, then the diff. */
export function parseShow(out: string): CommitDetails | null {
  const f = out.split("\0");
  if (f.length < 9) return null;
  return {
    hash: f[0]!.trim(),
    parents: f[1] ? f[1].split(" ").filter(Boolean) : [],
    author: f[2]!,
    email: f[3]!,
    authorTime: Number(f[4]) || 0,
    committer: f[5]!,
    committerTime: Number(f[6]) || 0,
    message: f[7]!.replace(/\n+$/, ""),
    diff: f.slice(8).join("\0").replace(/^\n+/, ""),
  };
}

// ---------------------------------------------------------------------------

export interface Branch {
  /** `refs/heads/main`, `refs/remotes/origin/main`. */
  ref: string;
  /** `main`, `origin/main`. */
  name: string;
  remote: boolean;
  current: boolean;
  shortHash: string;
  upstream: string | null;
  ahead: number;
  behind: number;
  /** The upstream branch was deleted on the remote. */
  gone: boolean;
  /** Committer time of the tip, seconds since the epoch. */
  time: number;
  subject: string;
}

export const BRANCH_FORMAT = "%(refname)%00%(refname:short)%00%(objectname:short)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(HEAD)%00%(committerdate:unix)%00%(symref)%00%(contents:subject)";

/** `git for-each-ref --format=<BRANCH_FORMAT> refs/heads refs/remotes`. */
export function parseBranches(out: string): Branch[] {
  const branches: Branch[] = [];
  for (const line of out.split("\n")) {
    if (!line) continue;
    const f = line.split("\0");
    if (f.length < 9) continue;
    const [ref, name, shortHash, upstream, track, head, time, symref] = f as [string, string, string, string, string, string, string, string];
    // `origin/HEAD` points at another remote branch; it is not one itself.
    if (symref) continue;
    const ahead = /ahead (\d+)/.exec(track);
    const behind = /behind (\d+)/.exec(track);
    branches.push({
      ref,
      name,
      remote: ref.startsWith("refs/remotes/"),
      current: head === "*",
      shortHash,
      upstream: upstream || null,
      ahead: ahead ? Number(ahead[1]) : 0,
      behind: behind ? Number(behind[1]) : 0,
      gone: track === "gone",
      time: Number(time) || 0,
      subject: f.slice(8).join("\0"),
    });
  }
  return branches;
}

export interface Stash {
  /** `stash@{0}`. */
  ref: string;
  index: number;
  hash: string;
  time: number;
  /** `On main: message` / `WIP on main: …`. */
  message: string;
}

export const STASH_FORMAT = "%gd%x00%H%x00%ct%x00%gs";

/** `git stash list --format=<STASH_FORMAT>`. */
export function parseStashList(out: string): Stash[] {
  const stashes: Stash[] = [];
  for (const line of out.split("\n")) {
    if (!line) continue;
    const f = line.split("\0");
    if (f.length < 4) continue;
    const m = /^stash@\{(\d+)\}$/.exec(f[0]!);
    if (!m) continue;
    stashes.push({ ref: f[0]!, index: Number(m[1]), hash: f[1]!, time: Number(f[2]) || 0, message: f.slice(3).join("\0") });
  }
  return stashes;
}
