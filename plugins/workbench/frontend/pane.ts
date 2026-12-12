// The content area of the window while a location tab is in front: one
// listing (the shell's subscription store) showing the active location tab,
// the location view's handle, and the rows of the selection it has seen.

import {
  AtomoError,
  basename,
  childUri,
  clearSelection,
  displayUri,
  emptySelection,
  invertSelection,
  isSelected,
  moveFocus,
  rangeBounds,
  rebase,
  sameLocation,
  selectAll,
  selectIds,
  selectOnly,
  selectRange,
  toggle,
  type Disposable,
  type InvocationSource,
  type ListingHandle,
  type ListingSpec,
  type LocationTabState,
  type LocationViewHandle,
  type PaneApi,
  type PluginContext,
  type Row,
  type SelectAction,
  type SelectionState,
} from "@atomo/sdk";
import { openWithOs, resolveContainers } from "./open";
import type { ViewSettings } from "./viewSettings";

const HISTORY_MAX = 100;

export function titleFor(uri: string): string {
  const name = basename(uri);
  if (name) return name;
  if (uri.startsWith("file:")) return displayUri(uri) || "/";
  return uri;
}

function sameSpec(a: ListingSpec, b: ListingSpec): boolean {
  return a.sort === b.sort && a.direction === b.direction && a.directoriesFirst === b.directoriesFirst && a.showHidden === b.showHidden && a.filter === b.filter;
}

/** What the pane needs from the workbench model. */
export interface PaneHost {
  activeLocationTab(): LocationTabState | undefined;
  updateLocationTab(tabId: string, fn: (t: LocationTabState) => LocationTabState, persist?: boolean): void;
  viewSettingsFor(uri: string): Promise<ViewSettings>;
  saveViewSettings(tab: LocationTabState): void;
}

export class Pane implements PaneApi {
  private view: LocationViewHandle | null = null;
  /** Rows of selected entries we have seen, so commands can resolve IDs to URIs. */
  private known = new Map<number, Row>();
  private readonly unsubscribe: () => void;
  private generation = 0;
  private loadSeq = 0;
  private pendingSelect: string | null = null;
  /** The tab and location the listing currently shows. */
  private loaded: { tabId: string; uri: string } | null = null;

  constructor(
    private readonly host: PaneHost,
    private readonly ctx: PluginContext,
    readonly listing: ListingHandle,
  ) {
    this.unsubscribe = listing.subscribe(() => this.onListingChange());
  }

  tab(): LocationTabState {
    const t = this.host.activeLocationTab();
    if (!t) throw new AtomoError("unavailable", "no location tab is in front");
    return t;
  }

  private setSelection(selection: SelectionState, persist = false) {
    const t = this.host.activeLocationTab();
    if (!t || t.selection === selection) return;
    this.host.updateLocationTab(t.id, (x) => ({ ...x, selection }), persist);
  }

  /** Keep focus and anchor on their rows across Resets; apply a pending reveal. */
  private onListingChange() {
    const st = this.listing.getState();
    if (st.generation === this.generation) return;
    this.generation = st.generation;
    const t = this.host.activeLocationTab();
    if (!t) return;
    const next = rebase(t.selection, (id) => this.listing.indexOfId(id), st.total);
    if (next !== t.selection) this.setSelection(next);
    if (this.pendingSelect !== null && st.generation > 0) {
      const name = this.pendingSelect;
      this.pendingSelect = null;
      void this.selectByName(name);
    }
  }

  private async selectByName(name: string) {
    const index = await this.listing.find(name, 0);
    if (index === null) return;
    const [row] = await this.listing.rows(index, index + 1);
    if (!row || row.name !== name) return;
    this.known = new Map([[row.id, row]]);
    this.setSelection(selectOnly(this.tab().selection, row.id, index));
    this.view?.focusIndex(index);
  }

  private async moveTo(t: LocationTabState, uri: string, history: { back: readonly string[]; forward: readonly string[] }) {
    const vs = await this.host.viewSettingsFor(uri);
    this.host.updateLocationTab(t.id, (x) => ({
      ...x,
      uri,
      title: titleFor(uri),
      back: history.back,
      forward: history.forward,
      viewMode: vs.viewMode,
      spec: { ...x.spec, sort: vs.sort, direction: vs.direction, filter: "" },
      selection: emptySelection,
    }));
  }

  /** Navigate the active tab (history push unless `replace`). */
  async go(uri: string, opts: { replace?: boolean; select?: string } = {}): Promise<void> {
    const t = this.host.activeLocationTab();
    if (!t) return;
    if (sameLocation(t.uri, uri) && !opts.select) return this.load(true);
    await this.moveTo(t, uri, {
      back: opts.replace ? t.back : [...t.back, t.uri].slice(-HISTORY_MAX),
      forward: opts.replace ? t.forward : [],
    });
    this.pendingSelect = opts.select ?? null;
    await this.load(true);
  }

  async back(): Promise<void> {
    const t = this.host.activeLocationTab();
    const prev = t?.back[t.back.length - 1];
    if (!t || prev === undefined) return;
    await this.moveTo(t, prev, { back: t.back.slice(0, -1), forward: [t.uri, ...t.forward].slice(0, HISTORY_MAX) });
    // Going back lands on the folder we came from, selected, as in Finder.
    this.pendingSelect = basename(t.uri) || null;
    await this.load(true);
  }

  async forward(): Promise<void> {
    const t = this.host.activeLocationTab();
    const next = t?.forward[0];
    if (!t || next === undefined) return;
    await this.moveTo(t, next, { back: [...t.back, t.uri].slice(-HISTORY_MAX), forward: t.forward.slice(1) });
    await this.load(true);
  }

  /**
   * Show the active location tab. Coming back to the tab the listing already
   * shows keeps it (and the selection) unless `force`.
   */
  async load(force: boolean, announce = true): Promise<void> {
    const t = this.host.activeLocationTab();
    if (!t) return;
    const shown = this.listing.getState();
    if (!force && this.loaded?.tabId === t.id && this.loaded.uri === t.uri && shown.status !== "idle") {
      if (!sameSpec(shown.spec, t.spec)) void this.listing.setSpec(t.spec);
      return;
    }
    const seq = ++this.loadSeq;
    this.known.clear();
    this.generation = 0;
    this.loaded = { tabId: t.id, uri: t.uri };
    await this.listing.open(t.uri, t.spec);
    if (seq !== this.loadSeq) return;
    if (announce) void this.ctx.events.publish("workbench.locationChanged", { uri: t.uri }).catch(() => {});
  }

  syncSpec() {
    const t = this.host.activeLocationTab();
    if (t) void this.listing.setSpec(t.spec);
  }

  setSpec(patch: Partial<ListingSpec>): void {
    const t = this.host.activeLocationTab();
    if (!t) return;
    const spec = { ...t.spec, ...patch };
    const persistLocation = patch.sort !== undefined || patch.direction !== undefined;
    this.host.updateLocationTab(t.id, (x) => ({ ...x, spec }), persistLocation);
    if (persistLocation) this.host.saveViewSettings({ ...t, spec });
    void this.listing.setSpec(spec);
  }

  setViewMode(viewMode: string) {
    const t = this.host.activeLocationTab();
    if (!t || t.viewMode === viewMode) return;
    this.host.updateLocationTab(t.id, (x) => ({ ...x, viewMode }));
    this.host.saveViewSettings({ ...t, viewMode });
  }

  // ---- selection ---------------------------------------------------------

  select(action: SelectAction): void {
    const t = this.host.activeLocationTab();
    if (!t) return;
    const sel = t.selection;
    switch (action.type) {
      case "click": {
        if (action.range) {
          void this.selectRangeTo(action.index, action.row.id);
        } else if (action.toggle) {
          // In "all" mode `ids` are exceptions, so toggling one deselects it.
          this.known.set(action.row.id, action.row);
          this.setSelection(toggle(sel, action.row.id, action.index));
        } else {
          this.known = new Map([[action.row.id, action.row]]);
          this.setSelection(selectOnly(sel, action.row.id, action.index));
        }
        return;
      }
      case "move": {
        const total = this.listing.getState().total;
        if (total === 0) return;
        const index = Math.max(0, Math.min(total - 1, action.index));
        const row = this.listing.getRow(index);
        if (action.toggleFocusOnly) {
          this.setSelection(moveFocus(sel, index, row?.fresh ? row.row.id : null));
          return;
        }
        if (!row?.fresh) {
          // Not loaded yet: move focus now, select when the page arrives.
          void this.listing.rows(index, index + 1).then(([r]) => r && this.select({ type: "move", index, extend: action.extend }));
          this.setSelection(moveFocus(sel, index, null));
          return;
        }
        if (action.extend) void this.selectRangeTo(index, row.row.id);
        else {
          this.known = new Map([[row.row.id, row.row]]);
          this.setSelection(selectOnly(sel, row.row.id, index));
        }
        return;
      }
      case "all":
        this.known.clear();
        this.setSelection(selectAll(sel));
        return;
      case "none":
        this.known.clear();
        this.setSelection(clearSelection(sel));
        return;
      case "invert":
        // Flipping `all` turns the selection into its exceptions and vice versa.
        this.setSelection(invertSelection(sel));
        return;
      case "ids":
        this.setSelection(selectIds(sel, action.ids));
        return;
    }
  }

  private async selectRangeTo(index: number, id: number) {
    const [lo, hi] = rangeBounds(this.tab().selection, index);
    const rows = await this.listing.rows(lo, hi + 1);
    this.known = new Map(rows.map((r) => [r.id, r]));
    this.setSelection(selectRange(this.tab().selection, rows.map((r) => r.id), index, id));
  }

  selectedRows(limit = Number.MAX_SAFE_INTEGER): Row[] {
    const t = this.host.activeLocationTab();
    if (!t) return [];
    const sel = t.selection;
    const out: Row[] = [];
    if (sel.all) {
      const total = this.listing.getState().total;
      for (let i = 0; i < total && out.length < limit; i++) {
        const r = this.listing.getRow(i);
        if (r?.fresh && !sel.ids.has(r.row.id)) out.push(r.row);
      }
      return out;
    }
    for (const id of sel.ids) {
      const r = this.known.get(id);
      if (r) out.push(r);
      if (out.length >= limit) break;
    }
    return out;
  }

  async resolveSelection(): Promise<string[]> {
    const t = this.host.activeLocationTab();
    if (!t) return [];
    const sel = t.selection;
    const known = sel.all ? [] : this.selectedRows();
    let rows = known;
    if (sel.all || known.length < sel.ids.size) {
      // "Select all", or IDs whose rows we never saw (e.g. after an invert): read the listing.
      const total = this.listing.getState().total;
      rows = (await this.listing.rows(0, total)).filter((r) => isSelected(sel, r.id));
    }
    return rows.map((r) => this.rowUri(r)).filter((u): u is string => u !== null);
  }

  rowUri(row: Row): string | null {
    const t = this.host.activeLocationTab();
    return t ? childUri(t.uri, row.name, row.kind === "directory") : null;
  }

  // ---- activation & menus ------------------------------------------------

  activate(row: Row, source: InvocationSource): void {
    const uri = this.rowUri(row);
    if (!uri) return; // non-navigable entries
    if (row.kind === "directory") {
      void this.go(uri);
      return;
    }
    // Archives open as folders; other files go to the OS.
    void resolveContainers(this.ctx, [uri])
      .then(({ containers }) => (containers[0] ? this.go(containers[0]) : openWithOs(this.ctx, [uri], source)))
      .catch(() => {}); // failures are reported by the command service
  }

  contextMenu(at: { x: number; y: number }, row: Row | null): void {
    const t = this.tab();
    if (row) {
      if (!isSelected(t.selection, row.id)) {
        const index = this.listing.indexOfId(row.id) ?? t.selection.focusIndex;
        this.known = new Map([[row.id, row]]);
        this.setSelection(selectOnly(t.selection, row.id, index));
      }
      this.ctx.ui.showContextMenu("resource/context", at);
    } else {
      this.known.clear();
      this.setSelection(clearSelection(t.selection));
      this.ctx.ui.showContextMenu("location/context", at);
    }
  }

  registerViewHandle(handle: LocationViewHandle): Disposable {
    this.view = handle;
    return {
      dispose: () => {
        if (this.view === handle) this.view = null;
      },
    };
  }

  viewHandle(): LocationViewHandle | null {
    return this.view;
  }

  focus(): void {
    this.view?.focus();
  }

  dispose() {
    this.unsubscribe();
    this.listing.close();
  }
}
