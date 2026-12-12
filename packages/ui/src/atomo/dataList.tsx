// DataList: a virtualized list over a pull-based, paged data source. Only
// the rows about to be shown are requested, so a source may be huge and may
// live across a boundary (a sandboxed plugin answers `rows` asynchronously).

import { useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { cn } from "../lib/utils";
import { Icon, type IconName } from "./icons";

export interface DataRow {
  id: string;
  label: string;
  description?: string;
  icon?: IconName;
  trailing?: string;
}

export interface DataSource {
  count: number;
  /** Bump to drop cached pages. */
  version?: number;
  rows(start: number, end: number): readonly DataRow[] | Promise<readonly DataRow[]>;
}

export interface DataListProps {
  source: DataSource;
  /** Fixed row height in px (default 28). */
  rowHeight?: number;
  onAction?(id: string): void;
  "aria-label": string;
  className?: string;
}

const PAGE = 64;
const OVERSCAN = 8;
/** Rows beyond this are not reachable by scrolling (browsers cap element height). */
export const DATA_LIST_MAX_ROWS = 500_000;

export function DataList({ source, rowHeight = 28, onAction, className, ...rest }: DataListProps) {
  const scroller = useRef<HTMLDivElement>(null);
  const [view, setView] = useState({ top: 0, height: 0 });
  const [, setTick] = useState(0);
  const pages = useRef(new Map<number, readonly DataRow[] | "loading">());
  const cacheKey = useRef<{ source: DataSource; version: number | undefined } | null>(null);
  const [focused, setFocused] = useState(0);
  const count = Math.min(Math.max(0, Math.floor(source.count)), DATA_LIST_MAX_ROWS);

  // A new source or version drops cached pages, during render, before they are read.
  if (cacheKey.current?.source !== source || cacheKey.current.version !== source.version) {
    if (cacheKey.current !== null) pages.current = new Map();
    cacheKey.current = { source, version: source.version };
  }

  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const measure = () => setView({ top: el.scrollTop, height: el.clientHeight });
    measure();
    const ro = typeof ResizeObserver === "function" ? new ResizeObserver(measure) : null;
    ro?.observe(el);
    return () => ro?.disconnect();
  }, []);

  const start = Math.max(0, Math.floor(view.top / rowHeight) - OVERSCAN);
  const end = Math.min(count, Math.ceil((view.top + view.height) / rowHeight) + OVERSCAN);

  useEffect(() => {
    let cancelled = false;
    const map = pages.current;
    for (let p = Math.floor(start / PAGE); p * PAGE < end; p++) {
      if (map.has(p)) continue;
      map.set(p, "loading");
      const from = p * PAGE;
      const to = Math.min(count, from + PAGE);
      Promise.resolve()
        .then(() => source.rows(from, to))
        .then(
          (rows) => {
            if (pages.current !== map) return;
            map.set(p, Array.isArray(rows) ? rows.slice(0, to - from) : []);
            if (!cancelled) setTick((t) => t + 1);
          },
          () => {
            if (pages.current === map) map.delete(p);
          },
        );
    }
    return () => {
      cancelled = true;
    };
  }, [start, end, count, source]);

  const rowAt = useCallback((i: number): DataRow | undefined => {
    const page = pages.current.get(Math.floor(i / PAGE));
    return page && page !== "loading" ? page[i % PAGE] : undefined;
  }, []);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    let next: number | null = null;
    if (e.key === "ArrowDown") next = Math.min(count - 1, focused + 1);
    else if (e.key === "ArrowUp") next = Math.max(0, focused - 1);
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = count - 1;
    else if (e.key === "Enter") {
      e.preventDefault();
      const row = rowAt(focused);
      if (row) onAction?.(row.id);
      return;
    }
    if (next === null || next < 0) return;
    e.preventDefault();
    setFocused(next);
    const el = scroller.current;
    if (!el) return;
    if (next * rowHeight < el.scrollTop) el.scrollTop = next * rowHeight;
    else if ((next + 1) * rowHeight > el.scrollTop + el.clientHeight) el.scrollTop = (next + 1) * rowHeight - el.clientHeight;
  };

  const items: ReactNode[] = [];
  for (let i = start; i < end; i++) {
    const row = rowAt(i);
    const isFocused = i === focused;
    items.push(
      <div
        key={row?.id ?? `i${i}`}
        role="option"
        aria-selected={isFocused}
        aria-posinset={i + 1}
        aria-setsize={count}
        className={cn("absolute inset-x-1 flex items-center gap-2 rounded-md px-2 text-sm", isFocused ? "bg-selection text-selection-foreground" : "hover:bg-accent")}
        style={{ top: i * rowHeight, height: rowHeight }}
        onClick={() => setFocused(i)}
        onDoubleClick={() => row && onAction?.(row.id)}
      >
        {row ? (
          <>
            {row.icon && <Icon name={row.icon} size={16} />}
            <span className="min-w-0 shrink truncate">{row.label}</span>
            {row.description && <span className={cn("min-w-0 flex-1 truncate text-xs", isFocused ? "text-selection-foreground/80" : "text-muted-foreground")}>{row.description}</span>}
            {row.trailing && <span className={cn("ml-auto shrink-0 text-xs", isFocused ? "text-selection-foreground/80" : "text-muted-foreground")}>{row.trailing}</span>}
          </>
        ) : (
          <span className="h-2 w-2/5 rounded-sm bg-muted" />
        )}
      </div>,
    );
  }

  return (
    <div
      ref={scroller}
      role="listbox"
      aria-label={rest["aria-label"]}
      tabIndex={0}
      className={cn("relative h-full min-h-0 flex-auto overflow-x-hidden overflow-y-auto outline-none [contain:strict] focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:ring-inset", className)}
      onKeyDown={onKeyDown}
      onScroll={(e) => setView({ top: e.currentTarget.scrollTop, height: e.currentTarget.clientHeight })}
    >
      <div className="relative w-full" style={{ height: count * rowHeight }}>
        {items}
      </div>
    </div>
  );
}
