// Pure helpers that turn git data into what the panels show.

import type { Branch, StatusCode, StatusEntry } from "../git/porcelain";
import type { DiffSource } from "../git/repo";

const STATUS_LABEL: Record<StatusCode, string> = {
  ".": "Unchanged",
  M: "Modified",
  T: "Type changed",
  A: "Added",
  D: "Deleted",
  R: "Renamed",
  C: "Copied",
  U: "Unmerged",
  "?": "Untracked",
  "!": "Ignored",
};

const CONFLICT_LABEL: Record<NonNullable<StatusEntry["conflict"]>, string> = {
  "both-modified": "Both modified",
  "both-added": "Both added",
  "both-deleted": "Both deleted",
  "added-by-us": "Added by us",
  "added-by-them": "Added by them",
  "deleted-by-us": "Deleted by us",
  "deleted-by-them": "Deleted by them",
};

/** The status letter that matters for a section (index side for staged, worktree side otherwise). */
export function statusCode(entry: StatusEntry, source: DiffSource): StatusCode {
  if (source === "untracked") return "?";
  if (source === "conflict") return "U";
  return source === "staged" ? entry.index : entry.worktree;
}

export function statusLabel(entry: StatusEntry, source: DiffSource): string {
  if (entry.conflict) return CONFLICT_LABEL[entry.conflict];
  return STATUS_LABEL[statusCode(entry, source)];
}

export function statusIcon(entry: StatusEntry, source: DiffSource): string {
  if (entry.submodule) return "package";
  switch (statusCode(entry, source)) {
    case "A":
      return "file-plus";
    case "?":
      return "file-plus";
    case "D":
      return "trash";
    case "R":
    case "C":
      return "forward";
    case "U":
      return "warning";
    default:
      return "edit";
  }
}

export function basename(path: string): string {
  const i = path.lastIndexOf("/");
  return i < 0 ? path : path.slice(i + 1);
}

export function dirname(path: string): string {
  const i = path.lastIndexOf("/");
  return i < 0 ? "" : path.slice(0, i);
}

/** `3 min ago`, `2 days ago`, then a date. */
export function relativeTime(seconds: number, now = Date.now()): string {
  if (!seconds) return "";
  const diff = Math.round((seconds * 1000 - now) / 1000);
  const abs = Math.abs(diff);
  const rtf = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
  if (abs < 60) return rtf.format(diff, "second");
  if (abs < 3600) return rtf.format(Math.round(diff / 60), "minute");
  if (abs < 86_400) return rtf.format(Math.round(diff / 3600), "hour");
  if (abs < 30 * 86_400) return rtf.format(Math.round(diff / 86_400), "day");
  return new Date(seconds * 1000).toLocaleDateString("en", { year: "numeric", month: "short", day: "numeric" });
}

export function fullDate(seconds: number): string {
  return seconds ? new Date(seconds * 1000).toLocaleString("en", { dateStyle: "medium", timeStyle: "short" }) : "";
}

/** `↑2 ↓1`, `gone`, or "". */
export function trackLabel(b: { ahead: number; behind: number; gone?: boolean }): string {
  if (b.gone) return "gone";
  return [b.ahead ? `↑${b.ahead}` : "", b.behind ? `↓${b.behind}` : ""].filter(Boolean).join(" ");
}

export function branchDescription(b: Branch): string {
  return [b.upstream ? `→ ${b.upstream}` : "", b.subject].filter(Boolean).join(" · ");
}

export interface FileTreeNode {
  id: string;
  label: string;
  icon?: string;
  trailing?: string;
  children?: FileTreeNode[];
}

/** Separator for tree IDs: never part of a path. */
const SEP = "\0";

export function fileId(source: DiffSource, path: string): string {
  return `${source}${SEP}${path}`;
}

export function parseFileId(id: string): { source: DiffSource; path: string } | null {
  const at = id.indexOf(SEP);
  if (at < 0) return null;
  const source = id.slice(0, at) as DiffSource;
  const path = id.slice(at + 1);
  if (path.startsWith(`dir${SEP}`)) return null;
  return { source, path };
}

/**
 * Files of one section as a folder tree. Folders with a single child folder
 * are merged into one node (`src/git`), like most git UIs do.
 */
export function fileTree(entries: readonly StatusEntry[], source: DiffSource): FileTreeNode[] {
  interface Dir {
    dirs: Map<string, Dir>;
    files: StatusEntry[];
  }
  const root: Dir = { dirs: new Map(), files: [] };
  for (const e of entries) {
    const parts = e.path.split("/");
    let dir = root;
    for (const part of parts.slice(0, -1)) {
      let next = dir.dirs.get(part);
      if (!next) dir.dirs.set(part, (next = { dirs: new Map(), files: [] }));
      dir = next;
    }
    dir.files.push(e);
  }
  const build = (dir: Dir, prefix: string): FileTreeNode[] => {
    const out: FileTreeNode[] = [];
    for (const [name, sub] of [...dir.dirs].sort(([a], [b]) => (a < b ? -1 : 1))) {
      let label = name;
      let node = sub;
      let path = prefix ? `${prefix}/${name}` : name;
      while (node.files.length === 0 && node.dirs.size === 1) {
        const [childName, child] = [...node.dirs][0]!;
        label = `${label}/${childName}`;
        path = `${path}/${childName}`;
        node = child;
      }
      out.push({ id: `${source}${SEP}dir${SEP}${path}`, label, icon: "folder", children: build(node, path) });
    }
    for (const e of [...dir.files].sort((a, b) => (a.path < b.path ? -1 : 1))) {
      out.push({ id: fileId(source, e.path), label: basename(e.path), icon: statusIcon(e, source), trailing: statusCode(e, source) });
    }
    return out;
  };
  return build(root, "");
}

/** IDs of every folder node, to expand them all. */
export function folderIds(nodes: readonly FileTreeNode[]): string[] {
  return nodes.flatMap((n) => (n.children ? [n.id, ...folderIds(n.children)] : []));
}
