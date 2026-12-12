// `ctx.workbench` for every plugin: a facade over the workbench model that
// `atomo.workbench` provides as the frontend service `atomo.workbench/model@1`.
// Before (or without) that plugin, it is an empty workbench.

import { emptySelection, type Disposable, type NavigateOptions, type OpenTabOptions, type PaneApi, type SelectionState, type TabPatch, type TabState, type WorkbenchApi, type WorkbenchService, type WorkbenchState } from "@atomo/sdk";
import { Emitter } from "./emitter";
import type { ServiceRegistry } from "./services";

export const WORKBENCH_SERVICE = "atomo.workbench/model@1";

export const EMPTY_WORKBENCH: WorkbenchState = {
  tabs: [],
  activeTabId: "",
  parts: { sidebar: true, inspector: false, panel: false },
  locationFocusRequest: 0,
};

export class WorkbenchProxy implements WorkbenchApi {
  private model: WorkbenchService | undefined;
  private sub: Disposable | null = null;
  private readonly changed = new Emitter<WorkbenchState>();
  private shownPane: PaneApi | null = null;

  constructor(services: ServiceRegistry) {
    const bind = () => {
      const next = services.getSync<WorkbenchService>(WORKBENCH_SERVICE);
      if (next === this.model) return;
      this.sub?.dispose();
      this.model = next;
      this.shownPane = null;
      this.sub = next ? next.onDidChange((s) => this.changed.emit(s)) : null;
      this.changed.emit(this.getState());
    };
    services.onDidChange((id) => id === WORKBENCH_SERVICE && bind());
    bind();
  }

  get available(): boolean {
    return !!this.model;
  }

  /** The model itself, for the shell's own bookkeeping (tab resources). */
  service(): WorkbenchService | undefined {
    return this.model;
  }

  getState(): WorkbenchState {
    return this.model?.getState() ?? EMPTY_WORKBENCH;
  }

  onDidChange(listener: (state: WorkbenchState) => void): Disposable {
    return this.changed.on(listener);
  }

  activePane(): PaneApi | null {
    const pane = this.model?.activePane() ?? null;
    if (pane) this.shownPane = pane;
    return pane;
  }

  /** The pane, also while a plugin tab is in front (the location view stays mounted then). */
  currentPane(): PaneApi | null {
    return this.activePane() ?? this.shownPane;
  }

  async navigate(uri: string, options?: NavigateOptions): Promise<void> {
    await this.model?.navigate(uri, options);
  }

  openTab(options?: OpenTabOptions): string | undefined {
    return this.model?.openTab(options);
  }

  updateTab(tabId: string, patch: TabPatch): void {
    this.model?.updateTab(tabId, patch);
  }

  async reveal(uri: string): Promise<void> {
    await this.model?.reveal(uri);
  }

  activateTab(tabId: string): void {
    this.model?.activateTab(tabId);
  }

  closeTab(tabId: string): void {
    this.model?.closeTab(tabId);
  }

  async resolveSelection(): Promise<string[]> {
    return (await this.model?.resolveSelection()) ?? [];
  }

  activeTab(): TabState | undefined {
    const s = this.getState();
    return s.tabs.find((t) => t.id === s.activeTabId);
  }

  /** The selection of the active location tab, or empty. */
  activeSelection(): SelectionState {
    const tab = this.activeTab();
    return tab?.kind === "location" ? tab.selection : emptySelection;
  }
}
