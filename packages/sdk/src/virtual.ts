// Virtual scrolling math for fixed-height rows, including lists taller than
// the browser can lay out.
//
// Browsers cap element height (WebKit/Blink at ~33.5M px, lower in places),
// and 1M rows × 24 px is already 24M px. Past MAX_SCROLL_HEIGHT the spacer is
// capped and scrollTop is mapped proportionally onto the real content offset.

export const MAX_SCROLL_HEIGHT = 15_000_000;

export interface Layout {
  /** Height of the scroll spacer element. */
  spacerHeight: number;
  /** Offset into the real (unscaled) content at the top of the viewport. */
  realTop: number;
  /** First and last (exclusive) row to render, overscan included. */
  start: number;
  end: number;
  /** First and last (exclusive) row actually visible. */
  firstVisible: number;
  endVisible: number;
}

function extents(total: number, rowHeight: number, viewport: number) {
  const contentHeight = total * rowHeight;
  const spacerHeight = Math.min(contentHeight, MAX_SCROLL_HEIGHT);
  const maxScroll = Math.max(0, spacerHeight - viewport);
  const realMax = Math.max(0, contentHeight - viewport);
  return { spacerHeight, maxScroll, realMax };
}

export function layout(total: number, rowHeight: number, viewport: number, scrollTop: number, overscan: number): Layout {
  const { spacerHeight, maxScroll, realMax } = extents(total, rowHeight, viewport);
  const clamped = Math.min(Math.max(scrollTop, 0), maxScroll);
  const realTop = maxScroll > 0 ? clamped * (realMax / maxScroll) : 0;
  const firstVisible = Math.min(total, Math.floor(realTop / rowHeight));
  const endVisible = Math.min(total, Math.ceil((realTop + viewport) / rowHeight));
  return {
    spacerHeight,
    realTop,
    firstVisible,
    endVisible,
    start: Math.max(0, firstVisible - overscan),
    end: Math.min(total, endVisible + overscan),
  };
}

/** The scrollTop that shows `index`, moving as little as possible. */
export function scrollTopFor(index: number, total: number, rowHeight: number, viewport: number, scrollTop: number): number {
  const { maxScroll, realMax } = extents(total, rowHeight, viewport);
  if (maxScroll <= 0) return 0;
  const ratio = realMax / maxScroll;
  const realTop = Math.min(Math.max(scrollTop, 0), maxScroll) * ratio;
  const rowTop = index * rowHeight;
  let target = realTop;
  if (rowTop < realTop) target = rowTop;
  else if (rowTop + rowHeight > realTop + viewport) target = rowTop + rowHeight - viewport;
  else return scrollTop;
  // Round toward the row so it is fully visible after the inverse mapping.
  const next = rowTop < realTop ? Math.floor(target / ratio) : Math.ceil(target / ratio);
  return Math.min(Math.max(next, 0), maxScroll);
}
