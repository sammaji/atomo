// Labels. Sizes use decimal units like the rest of Atomo (1 KB = 1000 bytes).

import { formatSize } from "@atomo/sdk";

export function formatBytes(bytes: number): string {
  return formatSize(Math.max(0, Math.round(bytes)));
}

/** `12345` → `12,345` (fixed separators, so labels do not depend on the worker's locale). */
export function formatCount(n: number): string {
  const s = String(Math.max(0, Math.round(n)));
  return s.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
}

/** `1 item`, `12,345 items`. */
export function plural(n: number, noun: string, nouns = `${noun}s`): string {
  return `${formatCount(n)} ${Math.round(n) === 1 ? noun : nouns}`;
}

/** `part / whole` as a percentage: one decimal below 10 %, `<0.1 %` for crumbs. */
export function formatPercent(part: number, whole: number): string {
  if (!(whole > 0) || !(part > 0)) return "0 %";
  const p = (part / whole) * 100;
  if (p >= 99.95) return "100 %";
  if (p < 0.1) return "<0.1 %";
  return `${p < 10 ? p.toFixed(1) : Math.round(p)} %`;
}

export function formatDuration(ms: number): string {
  if (!(ms > 0)) return "0 s";
  if (ms < 1000) return `${Math.round(ms)} ms`;
  const s = ms / 1000;
  if (s < 60) return `${s < 10 ? s.toFixed(1) : Math.round(s)} s`;
  const whole = Math.round(s);
  return `${Math.floor(whole / 60)} min ${String(whole % 60).padStart(2, "0")} s`;
}

const EIGHTHS = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];

/** A text bar for table cells (cells hold text only): `width` full blocks for 100 %, in eighths. */
export function bar(fraction: number, width = 12): string {
  const f = Number.isFinite(fraction) ? Math.min(1, Math.max(0, fraction)) : 0;
  const eighths = Math.round(f * width * 8);
  const full = Math.floor(eighths / 8);
  const part = EIGHTHS[eighths % 8]!;
  // A visible sliver for anything above zero.
  return full === 0 && !part && f > 0 ? "▏" : "█".repeat(full) + part;
}

/** The last segment of a URI, decoded (`file:///Users/me/` → `me`). */
export function uriName(uri: string): string {
  const segment = uri.replace(/[?#].*$/, "").replace(/^[a-z][a-z0-9+.-]*:\/*/i, "").split("/").filter(Boolean).pop();
  if (!segment) return "/";
  try {
    return decodeURIComponent(segment);
  } catch {
    return segment;
  }
}
