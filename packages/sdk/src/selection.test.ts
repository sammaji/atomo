import { describe, expect, it } from "vitest";
import {
  clearSelection,
  emptySelection,
  invertSelection,
  isSelected,
  moveFocus,
  rangeBounds,
  rebase,
  selectAll,
  selectionCount,
  selectOnly,
  selectRange,
  toggle,
} from "./selection";

// Rows in view order: index i has id ids[i] (IDs are stable, indices are not).
const ids = [50, 51, 52, 53, 54, 55];

describe("selection model", () => {
  it("click selects one row and sets anchor and focus", () => {
    const s = selectOnly(emptySelection, 52, 2);
    expect([...s.ids]).toEqual([52]);
    expect([s.anchorIndex, s.focusIndex, s.anchorId, s.focusId]).toEqual([2, 2, 52, 52]);
  });

  it("toggle adds and removes, moving the anchor", () => {
    let s = selectOnly(emptySelection, 50, 0);
    s = toggle(s, 53, 3);
    expect([...s.ids].sort()).toEqual([50, 53]);
    s = toggle(s, 50, 0);
    expect([...s.ids]).toEqual([53]);
    expect(s.anchorIndex).toBe(0);
  });

  it("shift-range selects anchor..target in either direction and keeps the anchor", () => {
    const s = selectOnly(emptySelection, 52, 2);
    const [lo, hi] = rangeBounds(s, 5);
    expect([lo, hi]).toEqual([2, 5]);
    const down = selectRange(s, ids.slice(lo, hi + 1), 5, 55);
    expect([...down.ids]).toEqual([52, 53, 54, 55]);
    expect(down.anchorIndex).toBe(2);
    const [lo2, hi2] = rangeBounds(down, 0);
    const up = selectRange(down, ids.slice(lo2, hi2 + 1), 0, 50);
    expect([...up.ids]).toEqual([50, 51, 52]);
    expect([up.anchorIndex, up.focusIndex]).toEqual([2, 0]);
  });

  it("select all is a flag with exceptions; invert flips it", () => {
    let s = selectAll(emptySelection);
    expect(selectionCount(s, 1_000_000)).toBe(1_000_000);
    s = toggle(s, 51, 1); // deselect one
    expect(isSelected(s, 51)).toBe(false);
    expect(isSelected(s, 52)).toBe(true);
    expect(selectionCount(s, 6)).toBe(5);
    const inv = invertSelection(s);
    expect([isSelected(inv, 51), isSelected(inv, 52)]).toEqual([true, false]);
    expect(selectionCount(clearSelection(s), 6)).toBe(0);
  });

  it("stays on the same entries across a Reset (re-sort)", () => {
    let s = selectOnly(emptySelection, 52, 2);
    s = selectRange(s, [52, 53], 3, 53);
    // Re-sorted descending: id 55 is now at 0 … id 50 at 5.
    const resorted = [...ids].reverse();
    const r = rebase(s, (id) => resorted.indexOf(id), resorted.length);
    expect([...r.ids]).toEqual([52, 53]); // same entries
    expect(r.focusIndex).toBe(resorted.indexOf(53));
    expect(r.anchorIndex).toBe(resorted.indexOf(52));
    expect(isSelected(r, 52)).toBe(true);
  });

  it("clamps focus when its row is gone and its index is out of range", () => {
    const s = moveFocus(emptySelection, 9, 999);
    expect(rebase(s, () => undefined, 4).focusIndex).toBe(3);
    const unchanged = selectOnly(emptySelection, 50, 0);
    expect(rebase(unchanged, () => 0, 6)).toBe(unchanged); // no-op keeps identity (no re-render)
  });
});
