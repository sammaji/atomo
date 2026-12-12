// Structured content: PropertyList, Tabs, Disclosure, Table, Toolbar.

import { Collapsible as CollapsiblePrimitive } from "radix-ui";
import { useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { cn } from "../lib/utils";
import { Tabs as ShadTabs, TabsContent, TabsList, TabsTrigger } from "../shadcn/tabs";
import { Table as ShadTable, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../shadcn/table";
import { Icon, type IconRef } from "./icons";

export interface PropertyListProps {
  items: ReadonlyArray<{ id?: string; label: ReactNode; value: ReactNode }>;
  className?: string;
}

export function PropertyList({ items, className }: PropertyListProps) {
  return (
    <dl className={cn("m-0 grid grid-cols-[minmax(72px,max-content)_1fr] gap-x-3 gap-y-1.5 text-sm", className)}>
      {items.map((item, i) => (
        <div key={item.id ?? i} className="contents">
          <dt className="m-0 text-right text-xs leading-5 text-muted-foreground">{item.label}</dt>
          <dd className="m-0 min-w-0 leading-5 [overflow-wrap:anywhere] select-text">{item.value}</dd>
        </div>
      ))}
    </dl>
  );
}

export interface TabsProps {
  items: ReadonlyArray<{ id: string; title: ReactNode; content: ReactNode; icon?: IconRef }>;
  selectedKey?: string;
  onSelectionChange?(id: string): void;
  /** `line`: an underline strip (panels); `pills` (default): a segmented control. */
  variant?: "pills" | "line";
  "aria-label"?: string;
  className?: string;
}

export function Tabs({ items, selectedKey, onSelectionChange, variant = "pills", className, ...rest }: TabsProps) {
  return (
    <ShadTabs
      value={selectedKey}
      defaultValue={selectedKey === undefined ? items[0]?.id : undefined}
      onValueChange={(v) => onSelectionChange?.(v)}
      className={cn("min-h-0 gap-0", className)}
    >
      <TabsList variant={variant === "line" ? "line" : "default"} aria-label={rest["aria-label"]} className={cn("shrink-0", variant === "line" ? "h-8 w-full justify-start border-b px-2" : "mx-2 mt-2")}>
        {items.map((t) => (
          <TabsTrigger key={t.id} value={t.id} className={cn("text-xs", variant === "line" && "flex-none px-2")}>
            {t.icon && <Icon name={t.icon} size={14} />}
            {t.title}
          </TabsTrigger>
        ))}
      </TabsList>
      {items.map((t) => (
        <TabsContent key={t.id} value={t.id} className="min-h-0 overflow-auto">
          {t.content}
        </TabsContent>
      ))}
    </ShadTabs>
  );
}

export interface DisclosureProps {
  title: ReactNode;
  defaultExpanded?: boolean;
  isExpanded?: boolean;
  onExpandedChange?(expanded: boolean): void;
  /** Rendered at the end of the header (outside the trigger). */
  actions?: ReactNode;
  /** `section`: a compact muted header, like a sidebar section title. */
  variant?: "default" | "section";
  children?: ReactNode;
  className?: string;
}

export function Disclosure({ title, defaultExpanded = true, isExpanded, onExpandedChange, actions, variant = "default", children, className }: DisclosureProps) {
  const section = variant === "section";
  return (
    <CollapsiblePrimitive.Root
      open={isExpanded}
      defaultOpen={isExpanded === undefined ? defaultExpanded : undefined}
      onOpenChange={onExpandedChange}
      className={cn("group/disclosure flex min-w-0 flex-col", className)}
    >
      <div className="group/header flex items-center gap-1">
        <CollapsiblePrimitive.Trigger
          className={cn(
            "flex min-w-0 flex-1 items-center gap-1.5 rounded-sm text-left outline-none focus-visible:ring-2 focus-visible:ring-ring/50",
            section ? "px-3 pt-3 pb-1 text-2xs font-semibold tracking-wide text-muted-foreground" : "px-1 py-1.5 text-sm font-semibold",
          )}
        >
          {!section && <Icon name="chevron-right" size={14} className="text-muted-foreground transition-transform group-data-[state=open]/disclosure:rotate-90" />}
          <span className="min-w-0 flex-1 truncate">{title}</span>
          {section && (
            <Icon name="chevron-right" size={12} className="opacity-0 transition group-hover/header:opacity-100 group-focus-visible/header:opacity-100 group-data-[state=open]/disclosure:rotate-90" />
          )}
        </CollapsiblePrimitive.Trigger>
        {actions && <div className={cn("flex items-center gap-0.5", section && "pr-2 opacity-0 transition-opacity group-hover/header:opacity-100 focus-within:opacity-100")}>{actions}</div>}
      </div>
      <CollapsiblePrimitive.Content className="min-w-0">{children}</CollapsiblePrimitive.Content>
    </CollapsiblePrimitive.Root>
  );
}

export interface TableColumn<T> {
  id: string;
  header: ReactNode;
  cell(row: T): ReactNode;
  align?: "start" | "end";
  className?: string;
  /** Clicking the header sorts by this value (uncontrolled), or reports `onSortChange`. */
  sortValue?(row: T): string | number;
}

export interface TableSort {
  column: string;
  direction: "asc" | "desc";
}

export interface TableProps<T> {
  columns: ReadonlyArray<TableColumn<T>>;
  rows: readonly T[];
  rowKey(row: T): string;
  /** Double click or Enter on a row. */
  onRowAction?(row: T): void;
  /** Controlled sort; without it the table sorts by `sortValue` itself. */
  sort?: TableSort | null;
  defaultSort?: TableSort;
  onSortChange?(sort: TableSort): void;
  selectionMode?: "none" | "single" | "multiple";
  selectedKeys?: Iterable<string>;
  onSelectionChange?(keys: Set<string>): void;
  empty?: ReactNode;
  "aria-label"?: string;
  className?: string;
}

/** Rows ordered by a column's `sortValue` (stable; unknown columns leave the order alone). */
export function sortRows<T>(rows: readonly T[], columns: ReadonlyArray<TableColumn<T>>, sort: TableSort | null | undefined): readonly T[] {
  const col = sort ? columns.find((c) => c.id === sort.column) : undefined;
  if (!sort || !col?.sortValue) return rows;
  const value = col.sortValue;
  const dir = sort.direction === "desc" ? -1 : 1;
  return rows
    .map((row, i) => ({ row, i, v: value(row) }))
    .sort((a, b) => {
      const c = typeof a.v === "number" && typeof b.v === "number" ? a.v - b.v : String(a.v).localeCompare(String(b.v), undefined, { numeric: true, sensitivity: "base" });
      return c !== 0 ? c * dir : a.i - b.i;
    })
    .map((x) => x.row);
}

/** The selection after clicking `key` (`toggle`: ⌘/Ctrl held). */
export function nextSelection(mode: "none" | "single" | "multiple", selected: ReadonlySet<string>, key: string, toggle: boolean): Set<string> | null {
  if (mode === "none") return null;
  if (mode === "single" || !toggle) return new Set([key]);
  const next = new Set(selected);
  if (next.has(key)) next.delete(key);
  else next.add(key);
  return next;
}

/** A small, non-virtualized table (settings, permissions, activity, git status). */
export function Table<T>({
  columns,
  rows,
  rowKey,
  onRowAction,
  sort: sortProp,
  defaultSort,
  onSortChange,
  selectionMode = "none",
  selectedKeys,
  onSelectionChange,
  empty,
  className,
  ...rest
}: TableProps<T>) {
  const [innerSort, setInnerSort] = useState<TableSort | null>(defaultSort ?? null);
  const [innerSelected, setInnerSelected] = useState<Set<string>>(() => new Set());
  const sort = sortProp !== undefined ? sortProp : innerSort;
  const selected = useMemo(() => (selectedKeys ? new Set(selectedKeys) : innerSelected), [selectedKeys, innerSelected]);
  const shown = useMemo(() => sortRows(rows, columns, sort), [rows, columns, sort]);

  const sortBy = (column: string) => {
    const next: TableSort = { column, direction: sort?.column === column && sort.direction === "asc" ? "desc" : "asc" };
    if (sortProp === undefined) setInnerSort(next);
    onSortChange?.(next);
  };
  const select = (key: string, toggle: boolean) => {
    const next = nextSelection(selectionMode, selected, key, toggle);
    if (!next) return;
    if (!selectedKeys) setInnerSelected(next);
    onSelectionChange?.(next);
  };

  return (
    <ShadTable aria-label={rest["aria-label"]} aria-multiselectable={selectionMode === "multiple" || undefined} className={cn("text-sm", className)}>
      <TableHeader>
        <TableRow className="hover:bg-transparent">
          {columns.map((c) => {
            const sortable = !!c.sortValue || (!!onSortChange && sortProp !== undefined);
            const active = sort?.column === c.id;
            return (
              <TableHead
                key={c.id}
                aria-sort={active ? (sort!.direction === "asc" ? "ascending" : "descending") : undefined}
                className={cn("h-7 text-xs text-muted-foreground", c.align === "end" && "text-right", c.className)}
              >
                {sortable ? (
                  <button type="button" className={cn("inline-flex items-center gap-1 rounded-sm outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50", active && "text-foreground")} onClick={() => sortBy(c.id)}>
                    {c.header}
                    {active && <Icon name={sort!.direction === "asc" ? "chevron-up" : "chevron-down"} size={12} />}
                  </button>
                ) : (
                  c.header
                )}
              </TableHead>
            );
          })}
        </TableRow>
      </TableHeader>
      <TableBody>
        {shown.length === 0 && empty !== undefined ? (
          <TableRow className="hover:bg-transparent">
            <TableCell colSpan={columns.length} className="py-6 text-center text-muted-foreground">
              {empty}
            </TableCell>
          </TableRow>
        ) : (
          shown.map((row) => {
            const key = rowKey(row);
            const isSelected = selected.has(key);
            const interactive = selectionMode !== "none" || !!onRowAction;
            return (
              <TableRow
                key={key}
                aria-selected={selectionMode !== "none" ? isSelected : undefined}
                data-state={isSelected ? "selected" : undefined}
                tabIndex={interactive ? 0 : undefined}
                className={cn(interactive && "cursor-default outline-none focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:ring-inset", isSelected && "bg-selection text-selection-foreground hover:bg-selection")}
                onClick={selectionMode !== "none" ? (e) => select(key, e.metaKey || e.ctrlKey) : undefined}
                onDoubleClick={onRowAction ? () => onRowAction(row) : undefined}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && onRowAction) {
                    e.preventDefault();
                    onRowAction(row);
                  } else if (e.key === " " && selectionMode !== "none") {
                    e.preventDefault();
                    select(key, true);
                  }
                }}
              >
                {columns.map((c) => (
                  <TableCell key={c.id} className={cn("py-1.5", c.align === "end" && "text-right", c.className)}>
                    {c.cell(row)}
                  </TableCell>
                ))}
              </TableRow>
            );
          })
        )}
      </TableBody>
    </ShadTable>
  );
}

export interface DataTableColumn {
  id: string;
  title: string;
  align?: "start" | "end";
  /** Clicking the header sorts by this column's cell values. */
  sortable?: boolean;
}

export interface DataTableRow {
  id: string;
  cells: Readonly<Record<string, string | number>>;
}

export interface DataTableProps {
  columns: ReadonlyArray<DataTableColumn>;
  rows: ReadonlyArray<DataTableRow>;
  /** Controlled sort; without it sortable columns sort the rows here. */
  sort?: TableSort | null;
  defaultSort?: TableSort;
  onSortChange?(sort: TableSort): void;
  selectionMode?: "none" | "single" | "multiple";
  selectedKeys?: Iterable<string>;
  onSelectionChange?(keys: Set<string>): void;
  /** Double click or Enter on a row. */
  onRowAction?(id: string): void;
  /** Shown when there are no rows. */
  empty?: string;
  "aria-label": string;
  className?: string;
}

/** A table described by data only (cells are text or numbers): the same in a sandbox as in-realm. */
export function DataTable({ columns, rows, onRowAction, empty, ...rest }: DataTableProps) {
  const cols = useMemo(
    () =>
      columns.map(
        (c): TableColumn<DataTableRow> => ({
          id: c.id,
          header: c.title,
          align: c.align,
          cell: (row) => row.cells[c.id] ?? "",
          sortValue: c.sortable ? (row) => row.cells[c.id] ?? "" : undefined,
        }),
      ),
    [columns],
  );
  return <Table columns={cols} rows={rows} rowKey={(r) => r.id} onRowAction={onRowAction ? (r) => onRowAction(r.id) : undefined} empty={empty} {...rest} />;
}

export interface ToolbarProps {
  "aria-label": string;
  children?: ReactNode;
  className?: string;
}

/** A row of controls; arrow keys move between them, Tab leaves the toolbar. */
export function Toolbar({ children, className, ...rest }: ToolbarProps) {
  const ref = useRef<HTMLDivElement>(null);
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    const target = e.target as HTMLElement;
    if (target.tagName === "INPUT" || target.isContentEditable) return;
    const items = [...(ref.current?.querySelectorAll<HTMLElement>("button:not([disabled]), [role=button]:not([aria-disabled=true])") ?? [])];
    const at = items.indexOf(target);
    if (at < 0) return;
    e.preventDefault();
    items[(at + (e.key === "ArrowRight" ? 1 : -1) + items.length) % items.length]?.focus();
  };
  return (
    <div ref={ref} role="toolbar" aria-label={rest["aria-label"]} className={cn("flex items-center gap-1", className)} onKeyDown={onKeyDown}>
      {children}
    </div>
  );
}
