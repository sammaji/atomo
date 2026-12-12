// Internal drag and drop: pointer events, not HTML5 DnD (Tauri's native drop
// handler disables HTML5 DnD on Windows). Drag selected rows onto a folder
// row, the list background, or any element with `data-drop-uri` (a sidebar
// place, say) → move (⌥ / Ctrl: copy) via `atomo.ops.moveTo` / `copyTo` as a
// `pointer` gesture.

import { basename, type PaneApi, type PluginContext } from "@atomo/sdk";

const THRESHOLD = 5;

interface Target {
  uri: string;
  el: HTMLElement;
}

function sameUri(a: string, b: string): boolean {
  const n = (u: string) => (u.length > 1 && u.endsWith("/") ? u.slice(0, -1) : u);
  return n(a) === n(b);
}

/** The drop target under a point: a `data-drop-uri` element, a folder row, or the list's background. */
export function dropTargetAt(ctx: PluginContext, x: number, y: number): Target | null {
  const hit = document.elementFromPoint(x, y);
  if (!(hit instanceof HTMLElement)) return null;
  const generic = hit.closest<HTMLElement>("[data-drop-uri]");
  if (generic?.dataset.dropUri) return { uri: generic.dataset.dropUri, el: generic };
  const view = hit.closest<HTMLElement>("[data-location-view]");
  const pane = view ? ctx.workbench.activePane() : null;
  if (!view || !pane) return null;
  const el = hit;
  const rowEl = el.closest<HTMLElement>("[data-index]");
  if (rowEl) {
    const cached = pane.listing.getRow(Number(rowEl.dataset.index));
    if (cached?.fresh && cached.row.kind === "directory") {
      const uri = pane.rowUri(cached.row);
      if (uri) return { uri, el: rowEl };
    }
  }
  return { uri: pane.tab().uri, el: view };
}

/**
 * Track a possible drag from a mousedown on a selected row. Returns false
 * from `wasDrag()` until the pointer moved past the threshold.
 */
export function trackDrag(ctx: PluginContext, pane: PaneApi, start: { x: number; y: number }): { wasDrag(): boolean } {
  let dragging = false;
  let ghost: HTMLDivElement | null = null;
  let hover: HTMLElement | null = null;
  let uris: Promise<string[]> | null = null;
  const source = pane.tab().uri;

  const setHover = (el: HTMLElement | null) => {
    if (hover === el) return;
    hover?.classList.remove("drop-target");
    hover = el;
    hover?.classList.add("drop-target");
  };

  const valid = async (t: Target | null): Promise<string | null> => {
    if (!t) return null;
    const list = await uris!;
    if (sameUri(t.uri, source)) return null; // dropping where they already are
    if (list.some((u) => sameUri(u, t.uri))) return null; // onto itself
    return t.uri;
  };

  const onMove = (e: MouseEvent) => {
    if (!dragging) {
      if (Math.hypot(e.clientX - start.x, e.clientY - start.y) < THRESHOLD) return;
      dragging = true;
      uris = ctx.workbench.resolveSelection();
      const rows = pane.selectedRows(2);
      ghost = document.createElement("div");
      ghost.className = "listview-drag-ghost";
      void uris.then((list) => {
        if (ghost) ghost.textContent = list.length === 1 ? decodeURIComponent(basename(list[0]!)) || rows[0]?.name || "1 item" : `${list.length} items`;
      });
      document.body.appendChild(ghost);
      document.body.classList.add("listview-dragging");
    }
    e.preventDefault();
    if (ghost) ghost.style.transform = `translate(${e.clientX + 12}px, ${e.clientY + 8}px)`;
    const t = dropTargetAt(ctx, e.clientX, e.clientY);
    setHover(t && !sameUri(t.uri, source) ? t.el : null);
    if (ghost) ghost.dataset.copy = String(e.altKey || e.ctrlKey);
  };

  const cleanup = () => {
    window.removeEventListener("mousemove", onMove, true);
    window.removeEventListener("mouseup", onUp, true);
    window.removeEventListener("keydown", onKey, true);
    setHover(null);
    ghost?.remove();
    ghost = null;
    document.body.classList.remove("listview-dragging");
  };

  const onUp = (e: MouseEvent) => {
    cleanup();
    if (!dragging) return;
    const copy = e.altKey || e.ctrlKey;
    const t = dropTargetAt(ctx, e.clientX, e.clientY);
    void valid(t).then(async (target) => {
      if (!target) return;
      const resources = await uris!;
      if (resources.length === 0) return;
      await ctx.commands
        .execute(copy ? "atomo.ops.copyTo" : "atomo.ops.moveTo", { target }, { source: "pointer", resources, reportErrors: true })
        .catch(() => {});
    });
  };

  const onKey = (e: KeyboardEvent) => {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopPropagation();
    dragging = false;
    cleanup();
  };

  window.addEventListener("mousemove", onMove, true);
  window.addEventListener("mouseup", onUp, true);
  window.addEventListener("keydown", onKey, true);
  return { wasDrag: () => dragging };
}
