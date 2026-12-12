// The icon view: virtualized rows of tiles over the pane's listing,
// with the same selection model, keyboard handling and type-ahead as the
// list view. Tiles show thumbnails from `atomo.thumbnails` (`atomo-thumb://`
// URLs, requested for the rendered tiles in per-frame batches, see thumbs.ts)
// and file-type icons until one is ready or when there is none.

import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import {
  isSelected,
  layout,
  scrollTopFor,
  useEvent,
  useFileIcons,
  useListingVersion,
  usePluginContext,
  useRegistry,
  useSelection,
  useSetting,
  type LocationViewHandle,
  type LocationViewProps,
  type Row,
  type ThumbResult,
  type ThumbsReadyEvent,
} from "@atomo/sdk";
import { Banner, EmptyState, Icon, Spinner, cn } from "@atomo/ui";
import { thumbKey, thumbnailFilter, thumbScale, ThumbStore, type VisibleItem } from "./thumbs";

const OVERSCAN_ROWS = 4;
const LABEL_HEIGHT = 34;
const TYPEAHEAD_RESET_MS = 900;

const GENERATORS_POINT = "atomo.thumbnails/generators";

/** One thumbnail store per grid, fed by `thumbnails.ready` events; tiles never call plugins. */
function isReadyEvent(v: unknown): v is ThumbsReadyEvent {
  return !!v && typeof v === "object" && Array.isArray((v as ThumbsReadyEvent).items);
}

function useThumbnails(): { store: ThumbStore; wants: (name: string) => boolean; scale: number } {
  const ctx = usePluginContext();
  const store = useMemo(
    () =>
      new ThumbStore({
        request: (uris, size, scale) => ctx.kernel.call<ThumbResult[]>("thumbnails.request", { uris, size, scale, priority: 1 }),
        cancel: (uris) => void ctx.kernel.call("thumbnails.cancel", { uris }).catch(() => {}),
      }),
    [ctx],
  );
  useEvent(["thumbnails.ready"], (e) => store.apply(isReadyEvent(e.payload) ? e.payload.items : []));
  const generators = useRegistry((s) => s.contributions[GENERATORS_POINT]);
  const wants = useMemo(() => {
    const specs = (generators ?? []).flatMap((c) => (Array.isArray(c.value) ? (c.value as Parameters<typeof thumbnailFilter>[0]) : []));
    return specs.length === 0 ? () => false : thumbnailFilter(specs);
  }, [generators]);
  useEffect(
    () => () => {
      store.setVisible([], 0, 1);
      store.flush();
    },
    [store],
  );
  return { store, wants, scale: thumbScale(typeof devicePixelRatio === "number" ? devicePixelRatio : 1) };
}

export function GridView({ pane, active }: LocationViewProps) {
  const listing = pane.listing;
  useListingVersion(listing);
  const state = listing.getState();
  const selection = useSelection();
  const iconFor = useFileIcons();
  const thumbs = useThumbnails();
  const visibleThumbs = useRef<VisibleItem[]>([]);
  const [tileSize] = useSetting<number>("view-grid.tileSize", 96);
  const tile = Math.max(64, Math.min(192, tileSize ?? 96));
  const rowHeight = tile + LABEL_HEIGHT;
  const scrollerRef = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [size, setSize] = useState({ width: 800, height: 600 });
  const typeahead = useRef({ buffer: "", at: 0 });

  const cols = Math.max(1, Math.floor((size.width - 16) / (tile + 12)));
  const total = state.total;
  const rowCount = Math.ceil(total / cols);
  const l = layout(rowCount, rowHeight, size.height, scrollTop, OVERSCAN_ROWS);
  const focusIndex = selection?.focusIndex ?? 0;

  useLayoutEffect(() => {
    const el = scrollerRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setSize({ width: el.clientWidth, height: el.clientHeight }));
    ro.observe(el);
    setSize({ width: el.clientWidth, height: el.clientHeight });
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    setScrollTop(0);
    if (scrollerRef.current) scrollerRef.current.scrollTop = 0;
  }, [state.uri]);

  const lastFirst = useRef(0);
  useLayoutEffect(() => {
    const velocity = l.firstVisible - lastFirst.current;
    lastFirst.current = l.firstVisible;
    const ahead = Math.min(Math.abs(velocity) * 3, 256) * cols;
    const start = l.start * cols;
    const end = l.end * cols;
    listing.ensure(velocity < 0 ? Math.max(0, start - ahead) : start, velocity > 0 ? end + ahead : end);
  });

  useLayoutEffect(() => {
    thumbs.store.setVisible(visibleThumbs.current, tile, thumbs.scale);
  });

  const scrollToIndex = useCallback(
    (index: number) => {
      const el = scrollerRef.current;
      if (!el) return;
      const next = scrollTopFor(Math.floor(index / cols), Math.ceil(listing.getState().total / cols), rowHeight, el.clientHeight, el.scrollTop);
      if (next !== el.scrollTop) el.scrollTop = next;
    },
    [listing, cols, rowHeight],
  );

  const moveTo = useCallback(
    (index: number, extend = false) => {
      const t = listing.getState().total;
      if (t === 0) return;
      const clamped = Math.max(0, Math.min(t - 1, index));
      pane.select({ type: "move", index: clamped, extend });
      scrollToIndex(clamped);
    },
    [listing, pane, scrollToIndex],
  );

  useEffect(() => {
    const handle: LocationViewHandle = {
      focusIndex: (i) => scrollToIndex(i),
      focus: () => scrollerRef.current?.focus(),
    };
    const d = pane.registerViewHandle(handle);
    return () => d.dispose();
  }, [pane, scrollToIndex]);

  // Take keyboard focus when the view comes back from behind a plugin tab, or the location changes.
  useEffect(() => {
    if (active && document.activeElement === document.body) scrollerRef.current?.focus({ preventScroll: true });
  }, [active, state.uri]);

  const onKeyDown = async (e: React.KeyboardEvent) => {
    if (e.metaKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) return; // navigation keybindings
    const page = Math.max(1, Math.floor(size.height / rowHeight) - 1) * cols;
    const extend = e.shiftKey;
    const keys: Record<string, () => void> = {
      ArrowRight: () => moveTo(focusIndex + 1, extend),
      ArrowLeft: () => moveTo(focusIndex - 1, extend),
      ArrowDown: () => moveTo(focusIndex + cols, extend),
      ArrowUp: () => moveTo(focusIndex - cols, extend),
      PageDown: () => moveTo(focusIndex + page, extend),
      PageUp: () => moveTo(focusIndex - page, extend),
      Home: () => moveTo(0, extend),
      End: () => moveTo(total - 1, extend),
      Escape: () => pane.select({ type: "none" }),
    };
    const action = keys[e.key];
    if (action && !e.altKey && !e.ctrlKey && !e.metaKey) {
      e.preventDefault();
      action();
      return;
    }
    const t = typeahead.current;
    const now = performance.now();
    const extending = now - t.at < TYPEAHEAD_RESET_MS;
    if (e.key.length === 1 && !e.metaKey && !e.ctrlKey && !e.altKey && (e.key !== " " || (extending && t.buffer))) {
      e.preventDefault();
      t.buffer = extending ? t.buffer + e.key : e.key;
      t.at = now;
      const found = await listing.find(t.buffer, total === 0 ? 0 : (extending ? focusIndex : focusIndex + 1) % total);
      if (found !== null && t.at === now) moveTo(found);
    }
  };

  const hitOf = (e: React.MouseEvent): { index: number; row: Row } | null => {
    const el = (e.target as HTMLElement).closest<HTMLElement>("[data-index]");
    if (!el) return null;
    const index = Number(el.dataset.index);
    const cached = listing.getRow(index);
    return cached?.fresh ? { index, row: cached.row } : null;
  };

  const tiles = [];
  const wanted: VisibleItem[] = [];
  for (let r = l.start; r < l.end; r++) {
    const top = r * rowHeight - l.realTop;
    for (let c = 0; c < cols; c++) {
      const i = r * cols + c;
      if (i >= total) break;
      const cached = listing.getRow(i);
      const row = cached?.row;
      const icon = row ? iconFor(row.name, row.kind) : null;
      const uri = row && cached?.fresh && row.kind === "file" && thumbs.wants(row.name) ? pane.rowUri(row) : null;
      if (uri && row) wanted.push({ uri, modified: row.modified });
      tiles.push(
        <Tile
          key={i}
          index={i}
          top={top}
          left={c * (tile + 12)}
          size={tile}
          row={row}
          stale={cached ? !cached.fresh : false}
          selected={!!row && !!selection && !!cached?.fresh && isSelected(selection, row.id)}
          focused={i === focusIndex}
          iconName={icon?.icon ?? "file"}
          iconColor={icon?.color ? `var(${icon.color})` : undefined}
          thumbKey={uri ? thumbKey(uri, tile, thumbs.scale) : null}
          thumbs={thumbs.store}
        />,
      );
    }
  }
  visibleThumbs.current = wanted;

  return (
    <div className="gridview flex min-h-0 min-w-0 flex-1 flex-col bg-background" data-location-view>
      <div
        ref={scrollerRef}
        className="gridview-scroller relative min-h-0 flex-1 overflow-x-hidden overflow-y-auto overscroll-contain p-2 outline-none"
        tabIndex={0}
        role="grid"
        aria-label="Files"
        aria-rowcount={rowCount}
        aria-colcount={cols}
        aria-multiselectable
        aria-busy={state.status === "loading" || undefined}
        data-focus-part="list"
        onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
        onKeyDown={onKeyDown}
        onMouseDown={(e) => {
          if (e.button !== 0) return;
          const hit = hitOf(e);
          if (!hit) return pane.select({ type: "none" });
          pane.select({ type: "click", index: hit.index, row: hit.row, toggle: e.metaKey || e.ctrlKey, range: e.shiftKey });
        }}
        onDoubleClick={(e) => {
          const hit = hitOf(e);
          if (hit) pane.activate(hit.row, "pointer");
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          pane.contextMenu({ x: e.clientX, y: e.clientY }, hitOf(e)?.row ?? null);
        }}
      >
        <div className="relative w-full [contain:strict]" style={{ height: l.spacerHeight + 16 }}>
          <div className="absolute inset-x-0 top-0 will-change-transform" style={{ transform: `translateY(${scrollTop}px)` }}>
            {tiles}
          </div>
        </div>
        {total === 0 && state.status === "complete" && (
          <Overlay>
            <EmptyState
              icon={state.spec.filter ? "search" : "folder-open"}
              title={state.spec.filter ? "No matches" : "This folder is empty"}
              description={state.spec.filter ? `Nothing here matches “${state.spec.filter}”.` : undefined}
            />
          </Overlay>
        )}
        {state.status === "error" && (
          <Overlay>
            <Banner tone="danger" title="Can’t show this folder" className="max-w-md">
              {state.error ?? undefined}
            </Banner>
          </Overlay>
        )}
        {total === 0 && state.status === "loading" && (
          <Overlay>
            <Spinner size="l" label="Loading" />
          </Overlay>
        )}
      </div>
    </div>
  );
}

/** Centered over the grid; clicks fall through to the scroller (deselect, context menu). */
function Overlay({ children }: { children: React.ReactNode }) {
  return <div className="pointer-events-none absolute inset-0 flex items-center justify-center p-6">{children}</div>;
}

interface TileProps {
  index: number;
  top: number;
  left: number;
  size: number;
  row: Row | undefined;
  stale: boolean;
  selected: boolean;
  focused: boolean;
  iconName: string;
  iconColor: string | undefined;
  thumbKey: string | null;
  thumbs: ThumbStore;
}

const noSubscription = () => () => {};

const Tile = memo(function Tile({ index, top, left, size, row, stale, selected, focused, iconName, iconColor, thumbKey: key, thumbs }: TileProps) {
  const subscribe = useCallback((cb: () => void) => (key ? thumbs.subscribe(key, cb) : noSubscription()), [thumbs, key]);
  const thumb = useSyncExternalStore(subscribe, () => (key ? thumbs.url(key) : null));
  const cls = cn("tile", selected && "selected", focused && "focused", stale && "stale", row?.hidden && "hidden-entry");
  return (
    <div className={cls} style={{ transform: `translate(${left}px, ${top}px)`, width: size + 8 }} role="gridcell" aria-selected={selected} data-index={index}>
      <div className="tile-art" style={{ width: size, height: size }}>
        {row ? (
          thumb ? (
            <img src={thumb} alt="" width={size} height={size} loading="lazy" decoding="async" draggable={false} onError={() => key && thumbs.markFailed(key)} />
          ) : (
            <Icon name={iconName} size={Math.round(size * 0.62)} color={iconColor} strokeWidth={1.25} />
          )
        ) : (
          <span className="tile-placeholder" />
        )}
      </div>
      <div className="tile-label" title={row?.name}>
        {row?.name ?? ""}
      </div>
    </div>
  );
});
