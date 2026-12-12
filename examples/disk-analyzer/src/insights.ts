// What the Insights panel shows, computed from the scan's tree only. The scan
// itemizes entries down to its depth limit and groups a folder's small
// children as `(other)`; whatever it did not itemize is reported as such, so
// totals here can be lower bounds.

import { mimeGroupOf } from "@atomo/sdk";
import { isFolder, isOther, type IndexedNode, type UsageIndex } from "./tree";

export interface Ranked {
  id: string;
  name: string;
  /** Below the scanned folder. */
  path: string;
  uri: string;
  size: number;
  count: number;
}

const ranked = (e: IndexedNode): Ranked => ({ id: e.id, name: e.node.name, path: e.path, uri: e.node.uri, size: e.node.size, count: e.node.count });

const bySize = (a: Ranked, b: Ranked) => b.size - a.size || a.path.localeCompare(b.path);

function top(entries: Iterable<IndexedNode>, n: number, keep: (e: IndexedNode) => boolean): Ranked[] {
  const out: Ranked[] = [];
  for (const e of entries) if (keep(e)) out.push(ranked(e));
  return out.sort(bySize).slice(0, Math.max(0, n));
}

const isFileLike = (e: IndexedNode) => !isFolder(e.node) && !isOther(e.node) && e.node.kind !== "special";

/** The `n` largest files the scan itemized. */
export function largestFiles(index: UsageIndex, n: number): Ranked[] {
  return top(index.nodes.values(), n, (e) => e.parent !== null && isFileLike(e));
}

/**
 * The `n` largest folders below the scanned one. A folder that is little
 * more than a wrapper (one subfolder holds at least `wrapperShare` of it) is
 * skipped in favour of that subfolder, so a chain like `a`, `a/b`, `a/b/c`
 * does not fill the list with the same bytes three times.
 */
export function largestFolders(index: UsageIndex, n: number, wrapperShare = 0.95): Ranked[] {
  const wrapper = (e: IndexedNode) =>
    e.node.size > 0 &&
    e.children.some((c) => {
      const child = index.nodes.get(c)!.node;
      return isFolder(child) && child.size >= e.node.size * wrapperShare;
    });
  return top(index.nodes.values(), n, (e) => e.parent !== null && isFolder(e.node) && !wrapper(e));
}

export type Category = "images" | "video" | "audio" | "documents" | "archives" | "code" | "other";

export const CATEGORY_LABELS: Record<Category, string> = {
  images: "Images",
  video: "Video",
  audio: "Audio",
  documents: "Documents",
  archives: "Archives",
  code: "Code",
  other: "Other files",
};

/** Design tokens matching Atomo's file-type colors. */
export const CATEGORY_COLORS: Record<Category, string> = {
  images: "var(--color-image)",
  video: "var(--color-video)",
  audio: "var(--color-audio)",
  documents: "var(--color-document)",
  archives: "var(--color-archive)",
  code: "var(--color-code)",
  other: "var(--color-file)",
};

/** By file name extension, the same table Atomo's list views use. */
export function categoryOf(name: string): Category {
  switch (mimeGroupOf(name, "file")) {
    case "image":
      return "images";
    case "video":
      return "video";
    case "audio":
      return "audio";
    case "document":
    case "text":
      return "documents";
    case "archive":
      return "archives";
    case "code":
      return "code";
    default:
      return "other";
  }
}

export interface CategoryRow {
  category: Category;
  label: string;
  bytes: number;
  files: number;
}

export interface CategoryBreakdown {
  /** Largest first; categories without files are left out. */
  rows: CategoryRow[];
  /** Bytes of the files the scan itemized (what `rows` add up to). */
  itemized: number;
  /** The rest of the total: `(other)` groups, folders past the depth limit, folders' own entries. */
  notItemized: number;
  total: number;
}

/** Approximate: only itemized files are classified, by extension. */
export function categoryBreakdown(index: UsageIndex): CategoryBreakdown {
  const sums = new Map<Category, CategoryRow>();
  let itemized = 0;
  for (const e of index.nodes.values()) {
    if (e.parent === null || !isFileLike(e)) continue;
    const category = categoryOf(e.node.name);
    const row = sums.get(category) ?? { category, label: CATEGORY_LABELS[category], bytes: 0, files: 0 };
    row.bytes += e.node.size;
    row.files += 1;
    sums.set(category, row);
    itemized += e.node.size;
  }
  const total = index.nodes.get(index.rootId)!.node.size;
  const rows = [...sums.values()].filter((r) => r.files > 0).sort((a, b) => b.bytes - a.bytes || a.label.localeCompare(b.label));
  return { rows, itemized, notItemized: Math.max(0, total - itemized), total };
}

export interface Unitemized {
  /** `(other)` groups: small children grouped by the scan. */
  otherGroups: number;
  otherBytes: number;
  otherItems: number;
  /** Folders past the depth limit: counted, not broken down. */
  deepFolders: number;
  deepBytes: number;
}

export function unitemized(index: UsageIndex): Unitemized {
  const out: Unitemized = { otherGroups: 0, otherBytes: 0, otherItems: 0, deepFolders: 0, deepBytes: 0 };
  for (const e of index.nodes.values()) {
    if (isOther(e.node)) {
      out.otherGroups++;
      out.otherBytes += e.node.size;
      out.otherItems += e.node.count;
    } else if (isFolder(e.node) && e.children.length === 0 && e.node.count > 0) {
      out.deepFolders++;
      out.deepBytes += e.node.size;
    }
  }
  return out;
}

/** Folder names that hold caches and build output by default (the setting overrides them). */
export const DEFAULT_CACHE_FOLDERS = [
  "node_modules",
  ".cache",
  "target",
  "build",
  "dist",
  "DerivedData",
  "__pycache__",
  ".gradle",
  ".next",
  ".nuxt",
  ".parcel-cache",
  ".pytest_cache",
  ".mypy_cache",
  ".tox",
  ".venv",
  "Pods",
  "Caches",
];

/** `*` matches any run of characters; case-insensitive (the default on macOS and Windows disks). */
export function nameMatcher(patterns: readonly string[]): (name: string) => boolean {
  const exact = new Set<string>();
  const globs: RegExp[] = [];
  for (const raw of patterns) {
    const p = raw.trim();
    if (!p) continue;
    if (p.includes("*")) globs.push(new RegExp(`^${p.split("*").map((s) => s.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join(".*")}$`, "i"));
    else exact.add(p.toLowerCase());
  }
  return (name) => exact.has(name.toLowerCase()) || globs.some((g) => g.test(name));
}

export interface CacheReport {
  folders: Ranked[];
  bytes: number;
}

/**
 * Folders whose name marks them as caches or build output, below the scanned
 * folder. A match is not searched further, so nested `node_modules` count once.
 */
export function findCaches(index: UsageIndex, patterns: readonly string[]): CacheReport {
  const matches = nameMatcher(patterns);
  const folders: Ranked[] = [];
  const stack = [...index.nodes.get(index.rootId)!.children];
  while (stack.length) {
    const e = index.nodes.get(stack.pop()!)!;
    if (!isFolder(e.node)) continue;
    if (matches(e.node.name)) folders.push(ranked(e));
    else stack.push(...e.children);
  }
  folders.sort(bySize);
  return { folders, bytes: folders.reduce((s, f) => s + f.size, 0) };
}
