import { describe, expect, it } from "vitest";
import { MAX_SCROLL_HEIGHT, layout, scrollTopFor } from "./virtual";

const H = 24;

describe("layout", () => {
  it("maps directly when the list fits", () => {
    const l = layout(1000, H, 240, 480, 5);
    expect(l.spacerHeight).toBe(24_000);
    expect(l.realTop).toBe(480);
    expect([l.firstVisible, l.endVisible]).toEqual([20, 30]);
    expect([l.start, l.end]).toEqual([15, 35]);
  });

  it("scales lists taller than the browser can lay out", () => {
    const total = 10_000_000;
    const top = layout(total, H, 600, 0, 0);
    expect(top.spacerHeight).toBe(MAX_SCROLL_HEIGHT);
    expect(top.firstVisible).toBe(0);
    const bottom = layout(total, H, 600, MAX_SCROLL_HEIGHT - 600, 0);
    expect(bottom.endVisible).toBe(total);
    expect(bottom.firstVisible).toBe(total - 25);
    const middle = layout(total, H, 600, (MAX_SCROLL_HEIGHT - 600) / 2, 0);
    expect(Math.abs(middle.firstVisible - total / 2)).toBeLessThan(20);
  });

  it("handles empty and short lists", () => {
    expect(layout(0, H, 600, 0, 10)).toMatchObject({ start: 0, end: 0, spacerHeight: 0 });
    expect(layout(3, H, 600, 100, 10)).toMatchObject({ start: 0, end: 3, realTop: 0 });
  });
});

describe("scrollTopFor", () => {
  it("does not move when the row is visible", () => {
    expect(scrollTopFor(12, 1000, H, 240, 240)).toBe(240);
  });

  it("scrolls the minimum to reveal a row", () => {
    expect(scrollTopFor(5, 1000, H, 240, 240)).toBe(120); // row above: align top
    expect(scrollTopFor(30, 1000, H, 240, 240)).toBe(31 * H - 240); // row below: align bottom
  });

  it("lands the row inside the viewport in scaled mode", () => {
    const total = 5_000_000;
    for (const index of [0, 1, 1_234_567, 2_500_000, total - 1]) {
      const st = scrollTopFor(index, total, H, 600, 0);
      const l = layout(total, H, 600, st, 0);
      expect(index).toBeGreaterThanOrEqual(l.firstVisible);
      expect(index).toBeLessThan(l.endVisible);
    }
  });
});
