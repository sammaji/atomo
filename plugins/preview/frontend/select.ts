// Picking a previewer. The kernel ranks contributions per resource
// (`preview.resolve`, winner first); the host narrows that to what it can
// render here: the surface, a runtime it supports (not `sandbox` previewers,
// which have no host yet), and a component that is actually declared. `priority:
// "option"` previewers (e.g. Hex, which matches any file) are never picked by
// default; they are offered under "Preview with…". Pure, so it is tested
// without a webview.

import type { PreviewerMatch, PreviewSurface } from "@atomo/sdk";

export type PreviewChoice =
  /** Render `match`; `alternatives` feed "Preview with…" (`match` included, ranked order). */
  | { kind: "render"; match: PreviewerMatch; alternatives: PreviewerMatch[] }
  /** Every usable previewer refuses the size: "Too large to preview · Open externally". */
  | { kind: "tooLarge"; match: PreviewerMatch; alternatives: PreviewerMatch[] }
  /** Nothing applies by default: file-type icon, metadata, Open/Reveal (and any `option` previewers). */
  | { kind: "none"; alternatives: PreviewerMatch[] };

/**
 * `matches` are `preview.resolve` results (best first); `hasComponent` says
 * whether a previewer's view is declared; `chosen` is the user's pick from
 * "Preview with…" (ignored when it is not usable here).
 */
export function choosePreviewer(
  matches: readonly PreviewerMatch[],
  surface: PreviewSurface,
  hasComponent: (id: string) => boolean,
  chosen?: string | null,
): PreviewChoice {
  const usable = matches.filter((m) => m.render !== "sandbox" && (m.surfaces.length === 0 || m.surfaces.includes(surface)) && hasComponent(m.id));
  const picked = chosen ? usable.find((m) => m.id === chosen) : undefined;
  if (picked) return picked.tooLarge ? { kind: "tooLarge", match: picked, alternatives: usable } : { kind: "render", match: picked, alternatives: usable };
  // The user's association always counts as a default.
  const defaults = usable.filter((m) => m.priority !== "option" || m.associated);
  if (defaults.length === 0) return { kind: "none", alternatives: usable };
  // The best previewer that can show this size; the "too large" fallback only when none can.
  const fits = defaults.find((m) => !m.tooLarge);
  if (fits) return { kind: "render", match: fits, alternatives: usable };
  return { kind: "tooLarge", match: defaults[0]!, alternatives: usable };
}

/** Next index when stepping through `count` items (wraps around), or null when there is nowhere to go. */
export function step(index: number, count: number, delta: number): number | null {
  if (count <= 1) return null;
  return (((index + delta) % count) + count) % count;
}
