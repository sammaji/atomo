// The workbench model: one window with a row of tabs. A location tab holds
// a location, a view mode, its sort, back/forward history and a selection of
// stable listing entry IDs; a plugin tab holds a tab view and its state.
// The pane shows whichever location tab is in front. Provided to every plugin
// as the frontend service `atomo.workbench/model@1` (`ctx.workbench`).

import {
  AtomoError,
  basename,
  emptySelection,
  isViewTabOptions,
  parentUri,
  type Disposable,
  type ListingSpec,
  type LocationTabState,
  type NavigateOptions,
  type OpenTabOptions,
  type PluginContext,
  type OpenViewTabOptions,
  type TabContribution,
  type TabPatch,
  type TabResource,
  type TabState,
  type ViewTabState,
  type WorkbenchService,
  type WorkbenchState,
} from "@atomo/sdk";
import { Pane, titleFor, type PaneHost } from "./pane";
import { parseSession, toSession, type SessionTab } from "./session";
import { cycleTarget, insertTab, moveTab, removeTab, sameViewTab } from "./tabs";
import { ViewSettingsResolver, type ViewSettings } from "./viewSettings";

const CLOSED_TABS_KEPT = 10;
const SAVE_DELAY_MS = 400;

let nextId = 1;
const newTabId = () => `tab${nextId++}`;

export class WorkbenchModel implements WorkbenchService, PaneHost {
  private state: WorkbenchState;
  readonly pane: Pane;
  readonly views: ViewSettingsResolver;
  private readonly listeners = new Set<(s: WorkbenchState) => void>();
  private saveTimer: ReturnType<typeof setTimeout> | null = null;
  private readonly disposables: Disposable[] = [];
  /** Recently closed tabs, newest last (Reopen Closed Tab). */
  private closed: TabState[] = [];
  /** The location tab that was in front most recently. */
  private lastLocationTabId: string;

  constructor(private readonly ctx: PluginContext) {
    this.views = new ViewSettingsResolver(ctx);
    this.pane = new Pane(this, ctx, ctx.listings.create());
    const home = this.makeLocationTab(ctx.env.homeUri, this.views.defaultViewMode(), this.views.defaultSpec());
    this.lastLocationTabId = home.id;
    this.state = { tabs: [home], activeTabId: home.id, parts: { sidebar: true, inspector: false, panel: false }, locationFocusRequest: 0 };
    this.disposables.push(ctx.settings.onDidChange(["workbench.showHidden", "workbench.directoriesFirst"], () => this.applyGlobalSpec()));
  }

  // ---- state plumbing ----------------------------------------------------

  getState(): WorkbenchState {
    return this.state;
  }

  onDidChange(listener: (s: WorkbenchState) => void): Disposable {
    this.listeners.add(listener);
    return { dispose: () => void this.listeners.delete(listener) };
  }

  private commit(next: WorkbenchState, persist = true) {
    if (next === this.state) return;
    this.state = next;
    const active = this.activeTab();
    if (active?.kind === "location") this.lastLocationTabId = active.id;
    for (const l of [...this.listeners]) {
      try {
        l(next);
      } catch (e) {
        console.error("[atomo.workbench] listener failed", e);
      }
    }
    if (persist) this.scheduleSave();
  }

  private updateTabState(tabId: string, fn: (t: TabState) => TabState, persist = true) {
    let changed = false;
    const tabs = this.state.tabs.map((t) => {
      if (t.id !== tabId) return t;
      const next = fn(t);
      changed ||= next !== t;
      return next;
    });
    if (changed) this.commit({ ...this.state, tabs }, persist);
  }

  updateLocationTab(tabId: string, fn: (t: LocationTabState) => LocationTabState, persist = true) {
    this.updateTabState(tabId, (t) => (t.kind === "location" ? fn(t) : t), persist);
  }

  activeTab(): TabState | undefined {
    return this.state.tabs.find((t) => t.id === this.state.activeTabId);
  }

  activeLocationTab(): LocationTabState | undefined {
    const t = this.activeTab();
    return t?.kind === "location" ? t : undefined;
  }

  tab(tabId: string): TabState | undefined {
    return this.state.tabs.find((t) => t.id === tabId);
  }

  setParts(parts: Partial<WorkbenchState["parts"]>) {
    this.commit({ ...this.state, parts: { ...this.state.parts, ...parts } });
  }

  requestLocationFocus() {
    this.commit({ ...this.state, locationFocusRequest: this.state.locationFocusRequest + 1 }, false);
  }

  // ---- view settings -----------------------------------------------------

  viewSettingsFor(uri: string): Promise<ViewSettings> {
    return this.views.forLocation(uri);
  }

  saveViewSettings(tab: LocationTabState): void {
    this.views.save(tab.uri, { viewMode: tab.viewMode, sort: tab.spec.sort, direction: tab.spec.direction });
  }

  private applyGlobalSpec() {
    const showHidden = this.ctx.settings.get<boolean>("workbench.showHidden") ?? false;
    const directoriesFirst = this.ctx.settings.get<boolean>("workbench.directoriesFirst") ?? true;
    const tabs = this.state.tabs.map((t) => (t.kind === "location" ? { ...t, spec: { ...t.spec, showHidden, directoriesFirst } } : t));
    this.commit({ ...this.state, tabs });
    this.pane.syncSpec();
  }

  // ---- tabs --------------------------------------------------------------

  makeLocationTab(uri: string, viewMode: string, spec: ListingSpec): LocationTabState {
    return { kind: "location", id: newTabId(), uri, title: titleFor(uri), viewMode, spec, back: [], forward: [], selection: emptySelection };
  }

  private tabContribution(view: string): TabContribution | undefined {
    for (const c of this.ctx.registry.contributions<TabContribution[]>("atomo.workbench/tabs")) {
      const found = Array.isArray(c.value) ? c.value.find((t) => t.id === view) : undefined;
      if (found) return found;
    }
    return undefined;
  }

  activePane(): Pane | null {
    return this.activeLocationTab() ? this.pane : null;
  }

  async navigate(uri: string, options: NavigateOptions = {}): Promise<void> {
    if (options.newTab) {
      this.openTab({ uri });
      return;
    }
    if (!this.activeLocationTab()) {
      // A plugin tab is in front: go back to the last location tab (or a new one) and navigate there.
      const last = this.tab(this.lastLocationTabId);
      if (last?.kind === "location") this.activateTab(last.id);
      else {
        this.openTab({ uri });
        return;
      }
    }
    await this.pane.go(uri, { replace: options.replace, select: options.select });
  }

  openTab(options: OpenTabOptions = {}): string | undefined {
    if (isViewTabOptions(options)) return this.openViewTab(options.view, options);
    const current = this.activeLocationTab() ?? (this.tab(this.lastLocationTabId) as LocationTabState | undefined);
    const uri = options.uri ?? current?.uri ?? this.ctx.env.homeUri;
    const tab = this.makeLocationTab(uri, current?.viewMode ?? this.views.defaultViewMode(), { ...(current?.spec ?? this.views.defaultSpec()), filter: "" });
    this.commit(insertTab(this.state, tab, options.background));
    if (!options.background) void this.pane.load(true);
    return tab.id;
  }

  private openViewTab(view: string, options: Omit<OpenViewTabOptions, "view">): string {
    const contribution = this.tabContribution(view);
    if (!contribution) throw new AtomoError("not_found", `no tab type "${view}" is contributed (atomo.workbench/tabs)`);
    const existing = this.state.tabs.find((t) => sameViewTab(t, view, options.state, options.resource?.uri));
    if (existing) {
      // Reopened on a resource it has no access to (yet): the shell grants it.
      if (existing.kind === "view" && options.resource && !existing.resource?.granted) {
        this.setTabResource(existing.id, { ...options.resource, granted: false });
      }
      if (!options.background) this.activateTab(existing.id);
      return existing.id;
    }
    const tab: ViewTabState = {
      kind: "view",
      id: newTabId(),
      view,
      title: options.title ?? contribution.title,
      icon: options.icon ?? contribution.icon,
      state: options.state,
      ...(options.resource ? { resource: { uri: options.resource.uri, access: options.resource.access, granted: false } } : {}),
    };
    this.commit(insertTab(this.state, tab, options.background));
    return tab.id;
  }

  /** Record a plugin tab's resource and whether it is granted (the shell calls this). */
  setTabResource(tabId: string, resource: TabResource): void {
    this.updateTabState(tabId, (t) => (t.kind === "view" ? { ...t, resource: { ...resource } } : t));
  }

  updateTab(tabId: string, patch: TabPatch): void {
    this.updateTabState(tabId, (t) => {
      if (t.kind !== "view") throw new AtomoError("invalid_params", "only plugin tabs can be updated");
      return {
        ...t,
        title: patch.title ?? t.title,
        icon: patch.icon ?? t.icon,
        state: "state" in patch ? patch.state : t.state,
      };
    });
  }

  activateTab(tabId: string) {
    if (this.state.activeTabId === tabId || !this.tab(tabId)) return;
    this.commit({ ...this.state, activeTabId: tabId });
    if (this.activeLocationTab()) void this.pane.load(false);
  }

  closeTab(tabId: string) {
    const tab = this.tab(tabId);
    if (!tab) return;
    if (this.state.tabs.length === 1) {
      // The window always keeps a tab: closing the last plugin tab goes home.
      if (tab.kind === "location") return;
      this.openTab({ uri: this.ctx.env.homeUri });
    }
    const wasActive = this.state.activeTabId === tabId;
    this.closed = [...this.closed, tab].slice(-CLOSED_TABS_KEPT);
    this.commit(removeTab(this.state, tabId));
    if (wasActive && this.activeLocationTab()) void this.pane.load(false);
  }

  closeOtherTabs(tabId: string) {
    const keep = this.tab(tabId);
    if (!keep) return;
    this.closed = [...this.closed, ...this.state.tabs.filter((t) => t.id !== tabId)].slice(-CLOSED_TABS_KEPT);
    this.commit({ ...this.state, tabs: [keep], activeTabId: tabId });
    if (keep.kind === "location") void this.pane.load(false);
  }

  reopenClosedTab() {
    const tab = this.closed.pop();
    if (!tab) return;
    // A grant belonged to the closed tab; the reopened one has to be granted again.
    const reopened: TabState = tab.kind === "view" && tab.resource ? { ...tab, resource: { ...tab.resource, granted: false } } : tab;
    this.commit(insertTab(this.state, { ...reopened, id: newTabId() }));
    if (tab.kind === "location") void this.pane.load(true);
  }

  cycleTab(delta: number) {
    const target = cycleTarget(this.state, delta);
    if (target) this.activateTab(target);
  }

  moveTab(tabId: string, index: number) {
    this.commit(moveTab(this.state, tabId, index));
  }

  async reveal(uri: string): Promise<void> {
    const parent = parentUri(uri);
    if (!parent) return this.navigate(uri);
    await this.navigate(parent, { select: basename(uri) });
  }

  async resolveSelection(): Promise<string[]> {
    return this.activeLocationTab() ? this.pane.resolveSelection() : [];
  }

  // ---- session -----------------------------------------------------------

  private scheduleSave() {
    if (this.saveTimer) clearTimeout(this.saveTimer);
    this.saveTimer = setTimeout(() => {
      this.saveTimer = null;
      this.saveNow();
    }, SAVE_DELAY_MS);
  }

  private saveNow() {
    void this.ctx.storage.set("session", toSession(this.state)).catch(() => {});
  }

  private restoreTab(t: SessionTab, spec: ListingSpec): TabState | null {
    if (t.kind === "view") {
      const contribution = this.tabContribution(t.view);
      if (!contribution) return null;
      return {
        kind: "view",
        id: newTabId(),
        view: t.view,
        title: t.title || contribution.title,
        icon: t.icon ?? contribution.icon,
        state: t.state,
        // Grants are not persisted: a restored tab regains access only when the user reopens it.
        ...(t.resource ? { resource: { ...t.resource, granted: false } } : {}),
      };
    }
    return {
      ...this.makeLocationTab(t.uri, this.views.resolveViewMode(t.viewMode) ?? this.views.defaultViewMode(), { ...spec, sort: t.sort, direction: t.direction }),
      back: t.back,
      forward: t.forward,
    };
  }

  /** Restore the last session (or open home) and load the tab in front. */
  async start(): Promise<void> {
    let restored = false;
    if (this.ctx.settings.get<boolean>("workbench.restoreSession") !== false) {
      try {
        const session = parseSession(await this.ctx.storage.get("session"));
        const spec = this.views.defaultSpec();
        const tabs = session ? session.tabs.map((t) => this.restoreTab(t, spec)).filter((t): t is TabState => t !== null) : [];
        if (session && tabs.length > 0) {
          const active = tabs[Math.min(session.activeTab, tabs.length - 1)]!;
          this.lastLocationTabId = tabs.find((t) => t.kind === "location")?.id ?? "";
          this.commit({ ...this.state, tabs, activeTabId: active.id, parts: session.parts }, false);
          restored = true;
        }
      } catch (e) {
        this.ctx.log.warn("could not restore the session", e);
      }
    }
    if (!restored) {
      // A fresh window: home, with its saved view settings.
      const tab = this.activeLocationTab()!;
      const vs = await this.viewSettingsFor(tab.uri);
      this.updateLocationTab(tab.id, (t) => ({ ...t, viewMode: vs.viewMode, spec: { ...t.spec, sort: vs.sort, direction: vs.direction } }), false);
    }
    if (this.activeLocationTab()) await this.pane.load(true, false);
  }

  dispose() {
    if (this.saveTimer) {
      clearTimeout(this.saveTimer);
      this.saveNow();
    }
    for (const d of this.disposables) d.dispose();
    this.pane.dispose();
  }
}
