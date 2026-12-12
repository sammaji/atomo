// Multi-selection summaries for the inspector. Pure.

import { kindLabel, type Row } from "@atomo/sdk";

export interface SelectionSummary {
  /** Items selected (may exceed the rows we know about after "select all"). */
  count: number;
  /** Rows the summary is computed from. */
  known: number;
  files: number;
  folders: number;
  /** Bytes of the known files (folders are not counted). */
  bytes: number;
  /** Most common kinds first. */
  kinds: Array<{ label: string; count: number }>;
}

const plural = (label: string, n: number) => {
  if (n === 1) return label;
  if (label === "Alias") return "Aliases";
  if (label.endsWith(" file") || label.endsWith(" image") || label.endsWith(" video") || label.endsWith(" archive") || label === "Folder" || label === "Document" || label === "Special file") return `${label}s`;
  return label;
};

export function summarize(rows: ReadonlyArray<Pick<Row, "name" | "kind" | "size">>, count: number): SelectionSummary {
  let files = 0;
  let folders = 0;
  let bytes = 0;
  const kinds = new Map<string, number>();
  for (const r of rows) {
    if (r.kind === "directory") folders++;
    else {
      files++;
      bytes += r.size;
    }
    const k = kindLabel(r.name, r.kind);
    kinds.set(k, (kinds.get(k) ?? 0) + 1);
  }
  return {
    count: Math.max(count, rows.length),
    known: rows.length,
    files,
    folders,
    bytes,
    kinds: [...kinds].map(([label, n]) => ({ label, count: n })).sort((a, b) => b.count - a.count || a.label.localeCompare(b.label)),
  };
}

/** "12 JPG images, 3 Folders and 2 other kinds" (at most `max` named kinds). */
export function kindsText(kinds: SelectionSummary["kinds"], max = 3): string {
  const named = kinds.slice(0, max).map((k) => `${k.count.toLocaleString()} ${plural(k.label, k.count)}`);
  const rest = kinds.length - max;
  if (rest > 0) named.push(`${rest} other ${rest === 1 ? "kind" : "kinds"}`);
  if (named.length <= 1) return named[0] ?? "";
  return `${named.slice(0, -1).join(", ")} and ${named[named.length - 1]}`;
}
