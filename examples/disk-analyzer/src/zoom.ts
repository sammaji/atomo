// What the chart is zoomed into and what is selected, shared by the chart,
// the breadcrumb, the contents table and the insights.

import { ancestry, isWithin, type UsageIndex } from "./tree";

export interface ViewState {
  /** The folder the chart shows as a whole. Always a node with children. */
  focusId: string;
  selectedId: string | null;
}

export type ViewAction =
  /** The chart drilled in or out (it reports only nodes it can show as a whole). */
  | { type: "focus"; id: string }
  | { type: "select"; id: string | null }
  | { type: "zoomOut" }
  /** Double click / Enter on a node: zoom into a folder with children, select anything else. */
  | { type: "open"; id: string }
  /** Bring a node into view (from the insights): focus it or its parent, and select it. */
  | { type: "show"; id: string };

export function initialView(index: UsageIndex): ViewState {
  return { focusId: index.rootId, selectedId: null };
}

function canFocus(index: UsageIndex, id: string): boolean {
  return (index.nodes.get(id)?.children.length ?? 0) > 0;
}

function withFocus(index: UsageIndex, state: ViewState, focusId: string): ViewState {
  const selectedId = state.selectedId !== null && isWithin(index, state.selectedId, focusId) ? state.selectedId : null;
  return focusId === state.focusId && selectedId === state.selectedId ? state : { focusId, selectedId };
}

export function reduceView(index: UsageIndex, state: ViewState, action: ViewAction): ViewState {
  switch (action.type) {
    case "focus":
      return index.nodes.has(action.id) ? withFocus(index, state, action.id) : state;
    case "select":
      if (action.id !== null && !index.nodes.has(action.id)) return state;
      return action.id === state.selectedId ? state : { ...state, selectedId: action.id };
    case "zoomOut": {
      const parent = index.nodes.get(state.focusId)?.parent;
      return parent ? withFocus(index, state, parent) : state;
    }
    case "open":
      if (canFocus(index, action.id)) return withFocus(index, state, action.id);
      return reduceView(index, state, { type: "select", id: action.id });
    case "show": {
      const entry = index.nodes.get(action.id);
      if (!entry) return state;
      const focusId = canFocus(index, action.id) ? action.id : (entry.parent ?? index.rootId);
      return { focusId, selectedId: action.id };
    }
  }
}

/** Keep what still exists after a rescan or a removal: the nearest surviving ancestor for the focus. */
export function revalidate(index: UsageIndex, state: ViewState, previous: UsageIndex | null): ViewState {
  let focusId = index.rootId;
  if (index.nodes.has(state.focusId) && canFocus(index, state.focusId)) focusId = state.focusId;
  else if (previous) {
    const trail = ancestry(previous, state.focusId).reverse();
    focusId = trail.find((id) => index.nodes.has(id) && canFocus(index, id)) ?? index.rootId;
  }
  const selectedId = state.selectedId !== null && index.nodes.has(state.selectedId) ? state.selectedId : null;
  return { focusId, selectedId };
}

export interface Crumb {
  id: string;
  label: string;
}

/** Root → focus, for the breadcrumb (click a crumb to zoom out to it). */
export function breadcrumb(index: UsageIndex, focusId: string): Crumb[] {
  return ancestry(index, focusId).map((id) => ({ id, label: index.nodes.get(id)!.node.name }));
}

/**
 * The contents table lists the focus's children; a node selected deeper in
 * the chart highlights the child it lies in.
 */
export function tableRowFor(index: UsageIndex, state: ViewState): string | null {
  if (state.selectedId === null) return null;
  const trail = ancestry(index, state.selectedId);
  const at = trail.indexOf(state.focusId);
  return at >= 0 && at + 1 < trail.length ? trail[at + 1]! : null;
}
