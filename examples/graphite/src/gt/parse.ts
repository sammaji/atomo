// Parsers for what gt and git print: `gt state` JSON, the PR cache gt keeps
// in the git directory, `for-each-ref`, `log` and `status --porcelain=v2 -z`.

/** A branch as `gt state` reports it. */
export interface TrackedBranch {
  name: string;
  trunk: boolean;
  /** The parent branch (none for a trunk). */
  parent: string | null;
  /** The parent's commit the branch was last stacked on. */
  base: string | null;
  needsRestack: boolean;
}

interface RawState {
  trunk?: unknown;
  needs_restack?: unknown;
  parents?: Array<{ ref?: unknown; sha?: unknown }>;
}

/** `gt state`: an object keyed by branch name. Anything before the JSON (a notice) is skipped. */
export function parseState(text: string): TrackedBranch[] {
  const start = text.search(/^\{/m);
  if (start < 0) throw new Error("gt state printed no JSON.");
  const raw = JSON.parse(text.slice(start)) as Record<string, RawState>;
  return Object.entries(raw).map(([name, b]) => {
    const parent = b.parents?.[0];
    return {
      name,
      trunk: b.trunk === true,
      parent: typeof parent?.ref === "string" ? parent.ref : null,
      base: typeof parent?.sha === "string" ? parent.sha : null,
      needsRestack: b.needs_restack === true,
    };
  });
}

export type PrState = "OPEN" | "MERGED" | "CLOSED";
export type ReviewDecision = "APPROVED" | "REVIEW_REQUIRED" | "CHANGES_REQUESTED" | null;

export interface PullRequest {
  number: number;
  title: string;
  body: string;
  state: PrState;
  draft: boolean;
  review: ReviewDecision;
  url: string;
  base: string;
}

/** `.graphite_pr_info` in the git directory: the PRs gt last fetched, by head branch. */
export function parsePrInfo(text: string): Map<string, PullRequest> {
  const out = new Map<string, PullRequest>();
  const data = JSON.parse(text) as { prInfos?: unknown };
  if (!Array.isArray(data.prInfos)) return out;
  for (const p of data.prInfos as Record<string, unknown>[]) {
    if (typeof p.headRefName !== "string" || typeof p.prNumber !== "number") continue;
    const state = p.state === "MERGED" || p.state === "CLOSED" ? p.state : "OPEN";
    const review = p.reviewDecision === "APPROVED" || p.reviewDecision === "REVIEW_REQUIRED" || p.reviewDecision === "CHANGES_REQUESTED" ? p.reviewDecision : null;
    out.set(p.headRefName, {
      number: p.prNumber,
      title: typeof p.title === "string" ? p.title : "",
      body: typeof p.body === "string" ? p.body : "",
      state,
      draft: p.isDraft === true,
      review,
      url: typeof p.url === "string" ? p.url : "",
      base: typeof p.baseRefName === "string" ? p.baseRefName : "",
    });
  }
  return out;
}

const SEP = "%00";
export const BRANCH_FORMAT = ["%(refname:short)", "%(objectname)", "%(subject)", "%(committerdate:unix)", "%(upstream:short)", "%(upstream:track,nobracket)"].join(SEP);

/** A local branch as `for-each-ref` reports it. */
export interface LocalBranch {
  name: string;
  oid: string;
  subject: string;
  time: number;
  upstream: string | null;
  ahead: number;
  behind: number;
  /** The upstream was deleted. */
  gone: boolean;
}

export function parseBranches(text: string): LocalBranch[] {
  return text
    .split("\n")
    .filter(Boolean)
    .map((line) => {
      const [name = "", oid = "", subject = "", time = "0", upstream = "", track = ""] = line.split("\0");
      return {
        name,
        oid,
        subject,
        time: Number(time) || 0,
        upstream: upstream || null,
        ahead: Number(/ahead (\d+)/.exec(track)?.[1] ?? 0),
        behind: Number(/behind (\d+)/.exec(track)?.[1] ?? 0),
        gone: track === "gone",
      };
    });
}

export const LOG_FORMAT = ["%H", "%h", "%s", "%an", "%at"].join("%x00") + "%x1e";

export interface Commit {
  hash: string;
  shortHash: string;
  subject: string;
  author: string;
  time: number;
}

export function parseLog(text: string): Commit[] {
  return text
    .split("\x1e")
    .map((r) => r.replace(/^\n/, ""))
    .filter(Boolean)
    .map((r) => {
      const [hash = "", shortHash = "", subject = "", author = "", time = "0"] = r.split("\0");
      return { hash, shortHash, subject, author, time: Number(time) || 0 };
    });
}

export type ChangeKind = "changed" | "untracked" | "conflict";

export interface Change {
  path: string;
  kind: ChangeKind;
  /** Has staged changes. */
  staged: boolean;
}

export interface WorkTree {
  /** The checked-out branch; null when HEAD is detached (as during a restack). */
  head: string | null;
  /** HEAD's commit; null before the first commit. */
  oid: string | null;
  changes: Change[];
}

/** `git status --porcelain=v2 -z --branch`. */
export function parseStatus(text: string): WorkTree {
  const tokens = text.split("\0");
  const tree: WorkTree = { head: null, oid: null, changes: [] };
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i]!;
    if (t.startsWith("# branch.head ")) {
      const head = t.slice("# branch.head ".length);
      tree.head = head === "(detached)" ? null : head;
    } else if (t.startsWith("# branch.oid ")) {
      const oid = t.slice("# branch.oid ".length);
      tree.oid = oid === "(initial)" ? null : oid;
    } else if (t.startsWith("1 ") || t.startsWith("2 ")) {
      const fields = t.split(" ");
      const xy = fields[1] ?? "..";
      // Ordinary entries have 8 fields before the path, renames 9 (and the old path follows).
      const path = fields.slice(t.startsWith("1 ") ? 8 : 9).join(" ");
      if (t.startsWith("2 ")) i++;
      tree.changes.push({ path, kind: "changed", staged: xy[0] !== "." });
    } else if (t.startsWith("u ")) {
      tree.changes.push({ path: t.split(" ").slice(10).join(" "), kind: "conflict", staged: false });
    } else if (t.startsWith("? ")) {
      tree.changes.push({ path: t.slice(2), kind: "untracked", staged: false });
    }
  }
  return tree;
}
