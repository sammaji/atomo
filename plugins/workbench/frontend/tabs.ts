// Pure operations on the tab strip, kept apart from the model so they can be
// tested without a shell.

import type { TabState, WorkbenchState } from "@atomo/sdk";

/** Insert `tab` right after the active tab; activate it unless `background`. */
export function insertTab(state: WorkbenchState, tab: TabState, background = false): WorkbenchState {
  const at = state.tabs.findIndex((t) => t.id === state.activeTabId);
  const tabs = [...state.tabs];
  tabs.splice(at + 1, 0, tab);
  return { ...state, tabs, activeTabId: background ? state.activeTabId : tab.id };
}

/**
 * Remove a tab. When it was in front, its right neighbour comes forward (the
 * left one at the end of the strip). The last tab is never removed here.
 */
export function removeTab(state: WorkbenchState, tabId: string): WorkbenchState {
  const at = state.tabs.findIndex((t) => t.id === tabId);
  if (at < 0 || state.tabs.length < 2) return state;
  const tabs = state.tabs.filter((t) => t.id !== tabId);
  const activeTabId = state.activeTabId === tabId ? tabs[Math.min(at, tabs.length - 1)]!.id : state.activeTabId;
  return { ...state, tabs, activeTabId };
}

/** The tab `delta` places from the active one, wrapping around. */
export function cycleTarget(state: WorkbenchState, delta: number): string | undefined {
  const n = state.tabs.length;
  if (n < 2) return undefined;
  const at = Math.max(0, state.tabs.findIndex((t) => t.id === state.activeTabId));
  return state.tabs[(((at + delta) % n) + n) % n]!.id;
}

/** Move a tab to `index` (clamped), keeping the active tab. */
export function moveTab(state: WorkbenchState, tabId: string, index: number): WorkbenchState {
  const from = state.tabs.findIndex((t) => t.id === tabId);
  if (from < 0) return state;
  const tabs = [...state.tabs];
  const [tab] = tabs.splice(from, 1);
  tabs.splice(Math.max(0, Math.min(tabs.length, index)), 0, tab!);
  return { ...state, tabs };
}

/**
 * Same view, equal state and the same resource: opening it again should bring
 * the existing tab forward.
 */
export function sameViewTab(tab: TabState, view: string, state: unknown, resourceUri?: string): boolean {
  if (tab.kind !== "view" || tab.view !== view) return false;
  if (resourceUri !== undefined && tab.resource?.uri !== resourceUri) return false;
  if (state === undefined) return true;
  try {
    return JSON.stringify(tab.state) === JSON.stringify(state);
  } catch {
    return false;
  }
}
