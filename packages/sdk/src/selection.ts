// The selection model shared by every location view.
//
// Selection is a set of stable listing entry IDs (they survive re-sorts and
// Resets), an anchor for range selection and a focus. "Select all" is a flag
// plus exceptions, so selecting a million rows costs nothing until a command
// actually needs the URIs. Pure functions; the workbench stores the state.

export interface SelectionState {
  /** When true, `ids` are the *unselected* exceptions. */
  readonly all: boolean;
  readonly ids: ReadonlySet<number>;
  /** Range anchor (index + id); index is re-derived after a Reset. */
  readonly anchorIndex: number | null;
  readonly anchorId: number | null;
  /** Keyboard focus (index + id). */
  readonly focusIndex: number;
  readonly focusId: number | null;
}

export const emptySelection: SelectionState = {
  all: false,
  ids: new Set(),
  anchorIndex: null,
  anchorId: null,
  focusIndex: 0,
  focusId: null,
};

export function isSelected(s: SelectionState, id: number): boolean {
  return s.all ? !s.ids.has(id) : s.ids.has(id);
}

export function selectionCount(s: SelectionState, total: number): number {
  return s.all ? Math.max(0, total - s.ids.size) : s.ids.size;
}

/** Plain click: exactly this row, which becomes anchor and focus. */
export function selectOnly(_s: SelectionState, id: number, index: number): SelectionState {
  return { all: false, ids: new Set([id]), anchorIndex: index, anchorId: id, focusIndex: index, focusId: id };
}

/** ⌘/Ctrl-click: toggle one row; it becomes anchor and focus. */
export function toggle(s: SelectionState, id: number, index: number): SelectionState {
  const ids = new Set(s.ids);
  if (ids.has(id)) ids.delete(id);
  else ids.add(id);
  return { ...s, ids, anchorIndex: index, anchorId: id, focusIndex: index, focusId: id };
}

/**
 * Shift-click / shift-arrow: select the anchor..index range. `rangeIds` are
 * the IDs of rows min(anchor, index)..max(anchor, index) inclusive, in view
 * order (the caller fetches them). Replaces the selection, keeps the anchor.
 */
export function selectRange(s: SelectionState, rangeIds: readonly number[], index: number, id: number): SelectionState {
  const anchorIndex = s.anchorIndex ?? index;
  const anchorId = s.anchorId ?? id;
  return { all: false, ids: new Set(rangeIds), anchorIndex, anchorId, focusIndex: index, focusId: id };
}

/** Range bounds for the anchor and a target index. */
export function rangeBounds(s: SelectionState, index: number): [number, number] {
  const a = s.anchorIndex ?? index;
  return [Math.min(a, index), Math.max(a, index)];
}

/** Move keyboard focus without changing the selection. */
export function moveFocus(s: SelectionState, index: number, id: number | null): SelectionState {
  return { ...s, focusIndex: index, focusId: id };
}

export function selectAll(s: SelectionState): SelectionState {
  return { ...s, all: true, ids: new Set() };
}

export function clearSelection(s: SelectionState): SelectionState {
  return { ...s, all: false, ids: new Set(), anchorIndex: null, anchorId: null };
}

export function invertSelection(s: SelectionState): SelectionState {
  return { ...s, all: !s.all };
}

/** Explicit IDs (e.g. reveal, select-after-create). */
export function selectIds(s: SelectionState, ids: readonly number[], focusIndex = s.focusIndex): SelectionState {
  const first = ids[0] ?? null;
  return { all: false, ids: new Set(ids), anchorIndex: focusIndex, anchorId: first, focusIndex, focusId: first };
}

/**
 * After a Reset (re-sort, filter, new batch) indices move but IDs don't.
 * `indexOf` maps an ID to its new index when known; focus and anchor follow
 * their rows. Selected IDs are untouched (rows that vanished just stop matching).
 */
export function rebase(s: SelectionState, indexOf: (id: number) => number | undefined, total: number): SelectionState {
  const focusIndex = s.focusId !== null ? (indexOf(s.focusId) ?? clamp(s.focusIndex, total)) : clamp(s.focusIndex, total);
  const anchorIndex = s.anchorId !== null ? (indexOf(s.anchorId) ?? s.anchorIndex) : s.anchorIndex;
  if (focusIndex === s.focusIndex && anchorIndex === s.anchorIndex) return s;
  return { ...s, focusIndex, anchorIndex };
}

function clamp(i: number, total: number): number {
  return Math.max(0, Math.min(i, Math.max(0, total - 1)));
}
