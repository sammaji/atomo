// Small keyboard-navigable collections: ListBox and Tree. For thousands of
// rows use DataList (virtualized) instead.

import { useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { cn } from "../lib/utils";
import { Icon, type IconRef } from "./icons";

const ROW = "flex min-h-7 cursor-default items-center gap-2 rounded-md px-2 text-sm outline-none";

/** Next index for a navigation key, or null when the key is not one. */
export function navigateIndex(key: string, index: number, count: number): number | null {
  if (count === 0) return null;
  switch (key) {
    case "ArrowDown":
      return Math.min(count - 1, index + 1);
    case "ArrowUp":
      return Math.max(0, index - 1);
    case "Home":
      return 0;
    case "End":
      return count - 1;
    case "PageDown":
      return Math.min(count - 1, index + 10);
    case "PageUp":
      return Math.max(0, index - 10);
    default:
      return null;
  }
}

export interface ListBoxItemData {
  id: string;
  label: string;
  description?: string;
  icon?: IconRef;
  iconColor?: string;
  trailing?: ReactNode;
  disabled?: boolean;
}

export interface ListBoxProps {
  items: ReadonlyArray<ListBoxItemData>;
  "aria-label": string;
  selectionMode?: "none" | "single" | "multiple";
  selectedKeys?: Iterable<string>;
  onSelectionChange?(keys: Set<string>): void;
  /** Enter, double click, or a click when nothing is selectable. */
  onAction?(id: string): void;
  renderItem?(item: ListBoxItemData): ReactNode;
  className?: string;
}

export function ListBox({ items, selectionMode = "none", selectedKeys, onSelectionChange, onAction, renderItem, className, ...rest }: ListBoxProps) {
  const selected = useMemo(() => new Set(selectedKeys ?? []), [selectedKeys]);
  const [focused, setFocused] = useState(() => Math.max(0, items.findIndex((i) => selected.has(i.id))));
  const list = useRef<HTMLDivElement>(null);
  const focusAt = Math.min(focused, Math.max(0, items.length - 1));

  const select = (item: ListBoxItemData, toggle: boolean) => {
    if (item.disabled || selectionMode === "none") return;
    if (selectionMode === "single" || !toggle) onSelectionChange?.(new Set([item.id]));
    else {
      const next = new Set(selected);
      if (next.has(item.id)) next.delete(item.id);
      else next.add(item.id);
      onSelectionChange?.(next);
    }
  };
  const move = (index: number) => {
    setFocused(index);
    list.current?.querySelector<HTMLElement>(`[data-index="${index}"]`)?.scrollIntoView({ block: "nearest" });
    const item = items[index];
    if (item && selectionMode === "single") select(item, false);
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const next = navigateIndex(e.key, focusAt, items.length);
    if (next !== null) {
      e.preventDefault();
      move(next);
      return;
    }
    const item = items[focusAt];
    if (!item || item.disabled) return;
    if (e.key === "Enter") {
      e.preventDefault();
      onAction?.(item.id);
    } else if (e.key === " " && selectionMode !== "none") {
      e.preventDefault();
      select(item, true);
    }
  };

  return (
    <div
      ref={list}
      role="listbox"
      aria-label={rest["aria-label"]}
      aria-multiselectable={selectionMode === "multiple" || undefined}
      aria-activedescendant={items[focusAt] ? `lb-${items[focusAt].id}` : undefined}
      tabIndex={0}
      className={cn("flex flex-col gap-px p-1 outline-none focus-visible:ring-2 focus-visible:ring-ring/50", className)}
      onKeyDown={onKeyDown}
    >
      {items.map((item, i) => {
        const isSelected = selected.has(item.id);
        return (
          <div
            key={item.id}
            id={`lb-${item.id}`}
            data-index={i}
            role="option"
            aria-selected={isSelected}
            aria-disabled={item.disabled || undefined}
            className={cn(
              ROW,
              "py-1",
              isSelected ? "bg-selection text-selection-foreground" : "hover:bg-accent",
              i === focusAt && !isSelected && "bg-accent/60",
              item.disabled && "opacity-50",
            )}
            onClick={(e) => {
              setFocused(i);
              if (selectionMode === "none") onAction?.(item.id);
              else select(item, e.metaKey || e.ctrlKey);
            }}
            onDoubleClick={() => selectionMode !== "none" && !item.disabled && onAction?.(item.id)}
          >
            {renderItem ? (
              renderItem(item)
            ) : (
              <>
                {item.icon && <Icon name={item.icon} size={16} color={isSelected ? undefined : item.iconColor} />}
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate">{item.label}</span>
                  {item.description && <span className={cn("truncate text-xs", isSelected ? "text-selection-foreground/80" : "text-muted-foreground")}>{item.description}</span>}
                </span>
                {item.trailing && <span className={cn("shrink-0 text-xs", isSelected ? "text-selection-foreground/80" : "text-muted-foreground")}>{item.trailing}</span>}
              </>
            )}
          </div>
        );
      })}
    </div>
  );
}

export interface TreeNode {
  id: string;
  label: string;
  icon?: IconRef;
  iconColor?: string;
  children?: TreeNode[];
  trailing?: ReactNode;
}

export interface TreeProps {
  items: ReadonlyArray<TreeNode>;
  "aria-label": string;
  selectedKey?: string | null;
  onAction?(id: string): void;
  expandedKeys?: Iterable<string>;
  defaultExpandedKeys?: Iterable<string>;
  onExpandedChange?(keys: Set<string>): void;
  className?: string;
}

interface FlatNode {
  node: TreeNode;
  level: number;
  parent: string | null;
}

/** Visible nodes in display order, given the expanded set. */
export function flattenTree(items: readonly TreeNode[], expanded: ReadonlySet<string>, level = 1, parent: string | null = null, out: FlatNode[] = []): FlatNode[] {
  for (const node of items) {
    out.push({ node, level, parent });
    if (node.children?.length && expanded.has(node.id)) flattenTree(node.children, expanded, level + 1, node.id, out);
  }
  return out;
}

export function Tree({ items, selectedKey, onAction, expandedKeys, defaultExpandedKeys, onExpandedChange, className, ...rest }: TreeProps) {
  const [inner, setInner] = useState(() => new Set(defaultExpandedKeys ?? []));
  const expanded = useMemo(() => (expandedKeys ? new Set(expandedKeys) : inner), [expandedKeys, inner]);
  const flat = useMemo(() => flattenTree(items, expanded), [items, expanded]);
  const [focusId, setFocusId] = useState<string | null>(selectedKey ?? null);
  const focusIndex = Math.max(0, flat.findIndex((f) => f.node.id === focusId));

  const setExpanded = (id: string, open: boolean) => {
    const next = new Set(expanded);
    if (open) next.add(id);
    else next.delete(id);
    if (!expandedKeys) setInner(next);
    onExpandedChange?.(next);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const current = flat[focusIndex];
    const next = navigateIndex(e.key, focusIndex, flat.length);
    if (next !== null) {
      e.preventDefault();
      setFocusId(flat[next]!.node.id);
      return;
    }
    if (!current) return;
    const hasChildren = !!current.node.children?.length;
    if (e.key === "ArrowRight") {
      e.preventDefault();
      if (hasChildren && !expanded.has(current.node.id)) setExpanded(current.node.id, true);
      else if (hasChildren) setFocusId(flat[focusIndex + 1]?.node.id ?? current.node.id);
    } else if (e.key === "ArrowLeft") {
      e.preventDefault();
      if (hasChildren && expanded.has(current.node.id)) setExpanded(current.node.id, false);
      else if (current.parent) setFocusId(current.parent);
    } else if (e.key === "Enter") {
      e.preventDefault();
      onAction?.(current.node.id);
    }
  };

  return (
    <div
      role="tree"
      aria-label={rest["aria-label"]}
      tabIndex={0}
      aria-activedescendant={flat[focusIndex] ? `tree-${flat[focusIndex].node.id}` : undefined}
      className={cn("flex flex-col gap-px px-1.5 py-0.5 outline-none focus-visible:ring-2 focus-visible:ring-ring/50", className)}
      onKeyDown={onKeyDown}
    >
      {flat.map(({ node, level }, i) => {
        const hasChildren = !!node.children?.length;
        const isOpen = expanded.has(node.id);
        const isSelected = selectedKey === node.id;
        return (
          <div
            key={node.id}
            id={`tree-${node.id}`}
            role="treeitem"
            aria-level={level}
            aria-expanded={hasChildren ? isOpen : undefined}
            aria-selected={isSelected}
            className={cn(ROW, "h-7", isSelected ? "bg-sidebar-accent font-medium" : "hover:bg-accent/70", i === focusIndex && "ring-1 ring-ring/30 ring-inset")}
            style={{ paddingInlineStart: `${(level - 1) * 14 + 4}px` }}
            onClick={() => {
              setFocusId(node.id);
              onAction?.(node.id);
            }}
          >
            {hasChildren ? (
              <button
                type="button"
                tabIndex={-1}
                aria-label={isOpen ? "Collapse" : "Expand"}
                className="flex size-4 items-center justify-center text-muted-foreground"
                onClick={(e) => {
                  e.stopPropagation();
                  setExpanded(node.id, !isOpen);
                }}
              >
                <Icon name="chevron-right" size={12} className={cn("transition-transform", isOpen && "rotate-90")} />
              </button>
            ) : (
              <span className="w-4 shrink-0" />
            )}
            {node.icon && <Icon name={node.icon} size={16} color={node.iconColor} />}
            <span className="min-w-0 flex-1 truncate">{node.label}</span>
            {node.trailing && <span className="shrink-0 text-xs text-muted-foreground">{node.trailing}</span>}
          </div>
        );
      })}
    </div>
  );
}
