// The details view: a virtualized window onto the pane's kernel listing.
// Renders only visible rows plus overscan, fetches pages from a layout effect
// (before paint) and further ahead in the direction of travel, dims stale rows
// from the previous generation, and handles selection, keyboard navigation and
// type-ahead (`listing.find`, in Rust).

import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import {
  formatSize,
  isSelected,
  kindLabel,
  layout,
  scrollTopFor,
  useFileIcons,
  useListingVersion,
  usePluginContext,
  useSelection,
  type FileIconSpec,
  type LocationViewHandle,
  type LocationViewProps,
  type Row,
  type SortKey,
} from "@atomo/sdk";
import { Banner, EmptyState, Icon, InlineEdit, Spinner, cn } from "@atomo/ui";
import { trackDrag } from "./drag";
import { useCutUris, useInlineRename } from "./editing";

export const ROW_HEIGHT = 24;
const OVERSCAN = 20;
const TYPEAHEAD_RESET_MS = 900;

interface Column {
  key: SortKey;
  label: string;
  className: string;
  min: number;
  width: number;
  align?: "right";
}

const DEFAULT_COLUMNS: Column[] = [
  { key: "name", label: "Name", className: "col-name", min: 160, width: 320 },
  { key: "size", label: "Size", className: "col-size", min: 60, width: 90, align: "right" },
  { key: "modified", label: "Date Modified", className: "col-modified", min: 100, width: 180 },
  { key: "kind", label: "Kind", className: "col-kind", min: 60, width: 130 },
];

const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

function isWidths(v: unknown): v is Record<string, number> {
  return !!v && typeof v === "object" && Object.values(v).every((n) => typeof n === "number" && Number.isFinite(n));
}

function useColumnWidths(): [Record<string, number>, (key: string, width: number) => void] {
  const ctx = usePluginContext();
  const [widths, setWidths] = useState<Record<string, number>>({});
  useEffect(() => {
    let live = true;
    void ctx.storage
      .get("columns")
      .then((w) => live && isWidths(w) && setWidths(w))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [ctx]);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const set = useCallback(
    (key: string, width: number) => {
      setWidths((prev) => {
        const next = { ...prev, [key]: width };
        if (timer.current) clearTimeout(timer.current);
        timer.current = setTimeout(() => void ctx.storage.set("columns", next).catch(() => {}), 300);
        return next;
      });
    },
    [ctx],
  );
  return [widths, set];
}

export function ListView({ pane, active }: LocationViewProps) {
  const listing = pane.listing;
  useListingVersion(listing);
  const state = listing.getState();
  const selection = useSelection();
  const iconFor = useFileIcons();
  const scrollerRef = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(600);
  const typeahead = useRef({ buffer: "", at: 0 });
  const [widths, setWidth] = useColumnWidths();
  const columns = DEFAULT_COLUMNS.map((c) => ({ ...c, width: Math.max(c.min, widths[c.key] ?? c.width) }));
  const template = `minmax(${columns[0]!.width}px, 1fr) ${columns
    .slice(1)
    .map((c) => `${c.width}px`)
    .join(" ")}`;

  const total = state.total;
  const l = layout(total, ROW_HEIGHT, viewport, scrollTop, OVERSCAN);
  const focusIndex = selection?.focusIndex ?? 0;

  useLayoutEffect(() => {
    const el = scrollerRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setViewport(el.clientHeight));
    ro.observe(el);
    setViewport(el.clientHeight);
    return () => ro.disconnect();
  }, []);

  // New location: back to the top.
  useEffect(() => {
    setScrollTop(0);
    if (scrollerRef.current) scrollerRef.current.scrollTop = 0;
  }, [state.uri]);

  // Fetch before paint, and further ahead in the direction of travel so a fast
  // scroll finds its next rows already cached.
  const lastFirst = useRef(0);
  useLayoutEffect(() => {
    const velocity = l.firstVisible - lastFirst.current;
    lastFirst.current = l.firstVisible;
    const ahead = Math.min(Math.abs(velocity) * 3, 4096);
    listing.ensure(velocity < 0 ? Math.max(0, l.start - ahead) : l.start, velocity > 0 ? l.end + ahead : l.end);
  });

  const scrollToIndex = useCallback(
    (index: number) => {
      const el = scrollerRef.current;
      if (!el) return;
      const next = scrollTopFor(index, listing.getState().total, ROW_HEIGHT, el.clientHeight, el.scrollTop);
      if (next !== el.scrollTop) el.scrollTop = next;
    },
    [listing],
  );

  const ctx = usePluginContext();
  const drag = useRef<{ wasDrag(): boolean } | null>(null);
  const focusList = useCallback(() => scrollerRef.current?.focus({ preventScroll: true }), []);
  const rename = useInlineRename(listing, scrollToIndex, focusList);
  const cut = useCutUris();
  const renameIndex = useRef(0);
  const editIndex = rename.editing ? (listing.indexOfId(rename.editing.rowId) ?? renameIndex.current) : 0;
  renameIndex.current = editIndex;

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

  // The handle the workbench uses to reveal, focus and rename.
  useEffect(() => {
    const handle: LocationViewHandle = {
      focusIndex: (i) => scrollToIndex(i),
      focus: () => scrollerRef.current?.focus(),
      editName: rename.begin,
    };
    const d = pane.registerViewHandle(handle);
    return () => d.dispose();
  }, [pane, scrollToIndex, rename.begin]);

  // Take keyboard focus when the view comes back from behind a plugin tab, or the location changes.
  useEffect(() => {
    if (active && document.activeElement === document.body) scrollerRef.current?.focus({ preventScroll: true });
  }, [active, state.uri]);

  const onKeyDown = async (e: React.KeyboardEvent) => {
    const page = Math.max(1, Math.floor(viewport / ROW_HEIGHT) - 1);
    const extend = e.shiftKey;
    const keys: Record<string, () => void> = {
      ArrowDown: () => moveTo(e.metaKey ? total - 1 : focusIndex + 1, extend),
      ArrowUp: () => moveTo(e.metaKey ? 0 : focusIndex - 1, extend),
      PageDown: () => moveTo(focusIndex + page, extend),
      PageUp: () => moveTo(focusIndex - page, extend),
      Home: () => moveTo(0, extend),
      End: () => moveTo(total - 1, extend),
      Escape: () => pane.select({ type: "none" }),
    };
    // ⌘↑/⌘↓ are navigation keybindings on macOS: leave them to the dispatcher.
    if (e.metaKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) return;
    const action = keys[e.key];
    if (action && !e.altKey && !(e.ctrlKey && e.key !== "Home" && e.key !== "End")) {
      e.preventDefault();
      action();
      return;
    }
    const t = typeahead.current;
    const now = performance.now();
    const extending = now - t.at < TYPEAHEAD_RESET_MS;
    // Space starts Quick Look unless it continues a type-ahead word.
    if (e.key.length === 1 && !e.metaKey && !e.ctrlKey && !e.altKey && (e.key !== " " || (extending && t.buffer))) {
      e.preventDefault();
      t.buffer = extending ? t.buffer + e.key : e.key;
      t.at = now;
      // A new search starts after the focused row; extending one re-checks it.
      const from = extending ? focusIndex : focusIndex + 1;
      const found = await listing.find(t.buffer, total === 0 ? 0 : from % total);
      if (found !== null && t.at === now) moveTo(found);
    }
  };

  // One delegated handler for every row (no per-row closures).
  const rowFromEvent = (e: React.MouseEvent): { index: number; row: Row } | null => {
    const el = (e.target as HTMLElement).closest<HTMLElement>("[data-index]");
    if (!el) return null;
    const index = Number(el.dataset.index);
    const cached = listing.getRow(index);
    return cached?.fresh ? { index, row: cached.row } : null;
  };
  const onMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return;
    const hit = rowFromEvent(e);
    if (!hit) {
      if ((e.target as HTMLElement).closest("[data-rows]") === null) pane.select({ type: "none" });
      return;
    }
    const toggle = e.metaKey || e.ctrlKey;
    drag.current = null;
    if (!toggle && !e.shiftKey && selection && isSelected(selection, hit.row.id) && (selection.all || selection.ids.size > 1)) {
      // Keep a multi-selection for a following drag/double-click; collapse on mouseup.
      drag.current = trackDrag(ctx, pane, { x: e.clientX, y: e.clientY });
      return;
    }
    pane.select({ type: "click", index: hit.index, row: hit.row, toggle, range: e.shiftKey });
    if (!toggle && !e.shiftKey && e.detail === 1) drag.current = trackDrag(ctx, pane, { x: e.clientX, y: e.clientY });
  };
  const onClick = (e: React.MouseEvent) => {
    if (drag.current?.wasDrag()) {
      drag.current = null;
      return;
    }
    if (e.metaKey || e.ctrlKey || e.shiftKey || e.detail > 1) return;
    const hit = rowFromEvent(e);
    if (hit && selection && isSelected(selection, hit.row.id) && (selection.all || selection.ids.size > 1)) {
      pane.select({ type: "click", index: hit.index, row: hit.row });
    }
  };
  const onDoubleClick = (e: React.MouseEvent) => {
    const hit = rowFromEvent(e);
    if (hit) pane.activate(hit.row, "pointer");
  };
  const onContextMenu = (e: React.MouseEvent) => {
    e.preventDefault();
    const hit = rowFromEvent(e);
    pane.contextMenu({ x: e.clientX, y: e.clientY }, hit?.row ?? null);
  };

  const rows = [];
  for (let i = l.start; i < l.end; i++) {
    const cached = listing.getRow(i);
    const row = cached?.row;
    rows.push(
      <RowView
        key={i}
        index={i}
        top={i * ROW_HEIGHT - l.realTop}
        row={row}
        stale={cached ? !cached.fresh : false}
        selected={!!row && !!selection && cached!.fresh && isSelected(selection, row.id)}
        focused={i === focusIndex}
        renaming={!!row && rename.editing?.rowId === row.id}
        cut={!!row && !!cut && cut.has(pane.rowUri(row))}
        {...iconProps(row ? iconFor(row.name, row.kind) : null)}
      />,
    );
  }

  const sortBy = (key: SortKey) => {
    const spec = state.spec;
    const direction = spec.sort === key ? (spec.direction === "asc" ? "desc" : "asc") : key === "name" || key === "kind" ? "asc" : "desc";
    pane.setSpec({ sort: key, direction });
  };

  return (
    <div className="listview flex min-h-0 min-w-0 flex-1 flex-col bg-background" data-location-view style={{ "--listview-cols": template } as CSSProperties}>
      <div className="relative z-[1] grid h-7 shrink-0 items-center border-b bg-background px-1.5" style={{ gridTemplateColumns: "var(--listview-cols)" }} role="row">
        {columns.map((c, ci) => {
          const sorted = state.spec.sort === c.key;
          return (
            <div
              key={c.key}
              className={cn("relative flex h-full min-w-0 items-center", ci > 0 && "before:absolute before:inset-y-1.5 before:left-0 before:w-px before:bg-border")}
              role="columnheader"
              aria-sort={ariaSort(sorted, state.spec.direction)}
            >
              <button
                type="button"
                className={cn(
                  "flex h-full min-w-0 flex-1 items-center gap-1 px-2.5 text-xs font-medium outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50",
                  c.align === "right" && "justify-end",
                  sorted ? "text-foreground" : "text-muted-foreground",
                )}
                onClick={() => sortBy(c.key)}
              >
                <span className="truncate">{c.label}</span>
                {sorted && <Icon name={state.spec.direction === "asc" ? "chevron-up" : "chevron-down"} size={12} className="text-muted-foreground" />}
              </button>
              <ColumnResizer width={c.width} min={c.min} onResize={(w) => setWidth(c.key, w)} />
            </div>
          );
        })}
      </div>
      <div
        ref={scrollerRef}
        className="listview-scroller relative min-h-0 flex-1 overflow-x-hidden overflow-y-auto overscroll-contain px-1.5 pt-0.5 outline-none"
        tabIndex={0}
        role="grid"
        aria-label="Files"
        aria-rowcount={total}
        aria-multiselectable
        aria-busy={state.status === "loading" || undefined}
        data-focus-part="list"
        onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
        onKeyDown={onKeyDown}
        onMouseDown={onMouseDown}
        onClick={onClick}
        onDoubleClick={onDoubleClick}
        onContextMenu={onContextMenu}
      >
        <div className="relative w-full [contain:strict]" style={{ height: l.spacerHeight }}>
          <div className="absolute inset-x-0 top-0 will-change-transform" data-rows style={{ transform: `translateY(${scrollTop}px)` }}>
            {rows}
            {rename.editing && (
              <div className="absolute left-[29px] z-[1] flex h-6 items-center" style={{ top: editIndex * ROW_HEIGHT - l.realTop, width: Math.max(80, columns[0]!.width - 40) }}>
                <InlineEdit
                  value={rename.editing.value}
                  selection={rename.editing.selection}
                  onChange={rename.setValue}
                  onCommit={(v) => rename.finish(v)}
                  onCancel={() => rename.finish(undefined)}
                  aria-label="Rename"
                  className="w-full text-sm"
                />
              </div>
            )}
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

/** Centered over the list; clicks fall through to the scroller (deselect, context menu). */
function Overlay({ children }: { children: React.ReactNode }) {
  return <div className="pointer-events-none absolute inset-0 flex items-center justify-center p-6">{children}</div>;
}

function ColumnResizer({ width, min, onResize }: { width: number; min: number; onResize(w: number): void }) {
  const start = useRef<{ x: number; w: number } | null>(null);
  return (
    <div
      className="absolute inset-y-0 -right-1 z-[2] w-2 cursor-col-resize touch-none"
      role="separator"
      aria-orientation="vertical"
      onPointerDown={(e) => {
        e.preventDefault();
        e.stopPropagation();
        (e.target as HTMLElement).setPointerCapture(e.pointerId);
        start.current = { x: e.clientX, w: width };
      }}
      onPointerMove={(e) => {
        if (!start.current) return;
        onResize(Math.max(min, Math.round(start.current.w + e.clientX - start.current.x)));
      }}
      onPointerUp={() => {
        start.current = null;
      }}
    />
  );
}

function ariaSort(active: boolean, direction: string): "ascending" | "descending" | "none" {
  if (!active) return "none";
  return direction === "asc" ? "ascending" : "descending";
}

interface RowProps {
  index: number;
  top: number;
  row: Row | undefined;
  stale: boolean;
  selected: boolean;
  focused: boolean;
  renaming: boolean;
  cut: boolean;
  iconName: string;
  iconColor: string | undefined;
}

function iconProps(spec: FileIconSpec | null): { iconName: string; iconColor: string | undefined } {
  return { iconName: spec?.icon ?? "file", iconColor: spec?.color ? `var(${spec.color})` : undefined };
}

const RowView = memo(function RowView({ index, top, row, stale, selected, focused, renaming, cut, iconName, iconColor }: RowProps) {
  const cls = cn("tr", selected && "selected", focused && "focused", stale && "stale", row?.hidden && "hidden-entry", cut && "cut", renaming && "renaming");
  return (
    <div className={cls} style={{ transform: `translateY(${top}px)` }} role="row" aria-rowindex={index + 1} aria-selected={selected} data-index={index}>
      {row ? (
        <>
          <span className="td col-name" role="gridcell">
            <Icon name={iconName} size={16} color={iconColor} className="row-icon" strokeWidth={1.6} />
            <span className="name">{row.name}</span>
          </span>
          <span className="td col-size" role="gridcell">
            {row.kind === "directory" ? "--" : formatSize(row.size)}
          </span>
          <span className="td col-modified" role="gridcell">
            {row.modified ? dateFormat.format(row.modified) : ""}
          </span>
          <span className="td col-kind" role="gridcell">
            {kindLabel(row.name, row.kind)}
          </span>
        </>
      ) : (
        <span className="td col-name placeholder" />
      )}
    </div>
  );
});
