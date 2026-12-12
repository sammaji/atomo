// `@atomo/ui/remote`: the remote face of the component library. Inside a
// plugin's sandbox worker these components render allowlisted custom
// elements (Remote DOM); the host mirrors them into the real `@atomo/ui`
// components. Same names and (data) props as the
// in-realm face, so a sandboxed plugin's bundle aliases `@atomo/ui` here and
// its source stays the same.
//
// Differences from the in-realm face: props are data only (no `className`,
// `style`, refs or DOM events); callbacks receive their value
// asynchronously; `PropertyList` values and `Tabs` contents may be elements;
// text fields and code editors keep their text on the host and report
// changes; tables, trees and list boxes take data (text) where the in-realm
// components also accept elements.

import "./polyfill";
import { createRemoteElement } from "@remote-dom/core/elements";
import { createRemoteComponent } from "@remote-dom/react";
import { createElement, useMemo, useRef, type ComponentType, type ReactNode } from "react";
import { PART_TAG, REMOTE_ELEMENTS, type ElementSpec, type PropRule } from "./spec";
import type { HierarchyChartProps } from "../atomo/charts/hierarchy";
import type { ListBoxItemData, ListBoxProps, TreeNode, TreeProps } from "../atomo/collections";
import type { DataTableProps } from "../atomo/data";
import type { DiffViewProps } from "../atomo/diff/DiffView";
import type { CodeEditorProps } from "../atomo/editor/types";
import type { SplitProps } from "../atomo/layout";
import type { MarkdownProps } from "../atomo/markdown/Markdown";

export { REMOTE_ELEMENTS } from "./spec";

function propertyType(rule: PropRule): unknown {
  switch (rule.type) {
    case "string":
    case "enum":
    case "icon":
    case "token":
      return String;
    case "number":
      return Number;
    // Not `Boolean`: Remote DOM would turn an unset boolean into `false`, and
    // "unset" matters (an unset `isExpanded` means uncontrolled, an unset
    // `defaultExpanded` means open). The host validates the type anyway.
    case "boolean":
      return Object;
    default:
      return Object;
  }
}

const elements = new Map<string, unknown>();

function defineElement(tag: string, spec: ElementSpec) {
  let El = elements.get(tag) ?? customElements.get(tag);
  if (!El) {
    const properties: Record<string, { type: unknown }> = {};
    for (const [name, rule] of Object.entries(spec.props)) properties[name] = { type: propertyType(rule) };
    El = createRemoteElement({ properties: properties as never, events: Object.values(spec.events) as never });
    customElements.define(tag, El as CustomElementConstructor);
  }
  elements.set(tag, El);
  return El;
}

/** A React component for `tag`: known props only, stable event handlers that receive the event's `detail`. */
function remote<P extends object>(tag: keyof typeof REMOTE_ELEMENTS): ComponentType<P> {
  const spec: ElementSpec = REMOTE_ELEMENTS[tag];
  const El = defineElement(tag, spec);
  const eventProps = Object.fromEntries(Object.entries(spec.events).map(([prop, event]) => [prop, { event }]));
  const Base = createRemoteComponent(tag as never, El as never, { eventProps: eventProps as never }) as unknown as ComponentType<Record<string, unknown>>;
  const eventNames = Object.keys(spec.events);
  function Remote(props: P) {
    const latest = useRef(props as Record<string, unknown>);
    latest.current = props as Record<string, unknown>;
    // One handler per event for the element's lifetime: re-renders don't churn listeners.
    const handlers = useMemo(
      () =>
        Object.fromEntries(
          eventNames.map((prop) => [prop, (e?: { detail?: unknown }) => (latest.current[prop] as ((v: unknown) => void) | undefined)?.(e?.detail)]),
        ),
      [],
    );
    const p = props as Record<string, unknown>;
    const out: Record<string, unknown> = {};
    for (const key of Object.keys(spec.props)) if (p[key] !== undefined) out[key] = p[key];
    for (const prop of eventNames) if (typeof p[prop] === "function") out[prop] = handlers[prop];
    const children: ReactNode[] = [p.children as ReactNode];
    for (const part of spec.parts ?? []) {
      if (p[part] != null) children.push(createElement(Part, { key: `part:${part}`, name: part }, p[part] as ReactNode));
    }
    return createElement(Base, out, ...children);
  }
  Remote.displayName = spec.name;
  return Remote;
}

const Part = remote<{ name: string; children?: ReactNode }>(PART_TAG);

type Space = "none" | "xs" | "s" | "m" | "l" | "xl";
type IconName = string;

export interface StackProps {
  gap?: Space;
  align?: "start" | "center" | "end" | "stretch";
  padding?: Space;
  grow?: boolean;
  children?: ReactNode;
}
export const Stack = remote<StackProps>("atomo-stack");

export interface InlineProps {
  gap?: Space;
  align?: "start" | "center" | "end" | "baseline" | "stretch";
  justify?: "start" | "center" | "end" | "between";
  wrap?: boolean;
  padding?: Space;
  grow?: boolean;
  children?: ReactNode;
}
export const Inline = remote<InlineProps>("atomo-inline");

/** Scrolls its content and fills the rest of its parent's height. */
export const ScrollView = remote<{ axis?: "y" | "x" | "both"; children?: ReactNode }>("atomo-scroll-view");

export interface TextProps {
  size?: "xs" | "s" | "m" | "l";
  tone?: "default" | "muted" | "subtle" | "danger" | "success" | "warning" | "accent";
  weight?: "regular" | "medium" | "semibold";
  truncate?: boolean;
  mono?: boolean;
  title?: string;
  children?: ReactNode;
}
export const Text = remote<TextProps>("atomo-text");
export const Heading = remote<{ level?: 1 | 2 | 3 | 4 | 5 | 6; children?: ReactNode }>("atomo-heading");
export const Code = remote<{ block?: boolean; children?: ReactNode }>("atomo-code");
/** No `href`: links only call `onPress` (navigate through `ctx.workbench`). */
export const Link = remote<{ onPress?: () => void; children?: ReactNode }>("atomo-link");
export const Badge = remote<{ tone?: "neutral" | "accent" | "success" | "warning" | "danger" | "info"; children?: ReactNode }>("atomo-badge");
/** `color` must be a design token: `var(--color-…)`. */
export const Icon = remote<{ name: IconName; size?: number; color?: string; label?: string }>("atomo-icon");
export const Divider = remote<object>("atomo-divider");
export const Kbd = remote<{ children?: ReactNode }>("atomo-kbd");

export interface ButtonProps {
  variant?: "primary" | "secondary" | "ghost" | "danger";
  size?: "s" | "m";
  icon?: IconName;
  onPress?: () => void;
  isDisabled?: boolean;
  "aria-label"?: string;
  children?: ReactNode;
}
export const Button = remote<ButtonProps>("atomo-button");

export interface TextFieldProps {
  label?: string;
  value?: string;
  defaultValue?: string;
  onChange?(value: string): void;
  placeholder?: string;
  description?: string;
  errorMessage?: string;
  isInvalid?: boolean;
  isDisabled?: boolean;
  isReadOnly?: boolean;
  isRequired?: boolean;
  type?: "text" | "search" | "url" | "email" | "number" | "password" | "tel";
  mono?: boolean;
  "aria-label"?: string;
}
export const TextField = remote<TextFieldProps>("atomo-text-field");

export interface CheckboxProps {
  isSelected?: boolean;
  onChange?(selected: boolean): void;
  isIndeterminate?: boolean;
  isDisabled?: boolean;
  "aria-label"?: string;
  children?: ReactNode;
}
export const Checkbox = remote<CheckboxProps>("atomo-checkbox");
export const Switch = remote<Omit<CheckboxProps, "isIndeterminate">>("atomo-switch");

export interface SelectItem {
  id: string;
  label: string;
  description?: string;
}
export interface SelectProps {
  label?: string;
  items: ReadonlyArray<SelectItem>;
  selectedKey: string | null;
  onSelectionChange(id: string): void;
  isDisabled?: boolean;
  "aria-label"?: string;
}
export const Select = remote<SelectProps>("atomo-select");

export interface BannerProps {
  tone?: "info" | "success" | "warning" | "danger";
  title?: string;
  actions?: ReactNode;
  onDismiss?(): void;
  children?: ReactNode;
}
export const Banner = remote<BannerProps>("atomo-banner");
export const EmptyState = remote<{ icon?: IconName; title: string; description?: string; actions?: ReactNode }>("atomo-empty-state");
export const Progress = remote<{ value?: number; label?: string; showValue?: boolean }>("atomo-progress");
export const Spinner = remote<{ size?: "s" | "m" | "l"; label?: string }>("atomo-spinner");

const PropertyListEl = remote<{ children?: ReactNode }>("atomo-property-list");
const PropertyEl = remote<{ label?: string; children?: ReactNode }>("atomo-property");

export interface PropertyListProps {
  items: ReadonlyArray<{ id?: string; label: ReactNode; value: ReactNode }>;
}
/** Labels are text; values may be elements. */
export function PropertyList({ items }: PropertyListProps) {
  return createElement(
    PropertyListEl,
    null,
    items.map((item, i) => createElement(PropertyEl, { key: item.id ?? i, label: typeof item.label === "string" || typeof item.label === "number" ? String(item.label) : "" }, item.value)),
  );
}

const TabsEl = remote<{ selectedKey?: string; onSelectionChange?(id: string): void; "aria-label"?: string; children?: ReactNode }>("atomo-tabs");
const TabEl = remote<{ tabId: string; title: string; icon?: IconName; children?: ReactNode }>("atomo-tab");

export interface TabsProps {
  items: ReadonlyArray<{ id: string; title: ReactNode; content: ReactNode; icon?: IconName }>;
  selectedKey?: string;
  onSelectionChange?(id: string): void;
  "aria-label"?: string;
}
export function Tabs({ items, ...rest }: TabsProps) {
  return createElement(
    TabsEl,
    rest,
    items.map((t) => createElement(TabEl, { key: t.id, tabId: t.id, title: typeof t.title === "string" ? t.title : t.id, icon: t.icon }, t.content)),
  );
}

export interface DisclosureProps {
  title: string;
  defaultExpanded?: boolean;
  isExpanded?: boolean;
  onExpandedChange?(expanded: boolean): void;
  actions?: ReactNode;
  variant?: "default" | "section";
  children?: ReactNode;
}
export const Disclosure = remote<DisclosureProps>("atomo-disclosure");

export interface CardProps {
  title?: string;
  description?: string;
  /** Rendered at the top right of the header. */
  action?: ReactNode;
  children?: ReactNode;
}
export const Card = remote<CardProps>("atomo-card");

export interface DataRow {
  id: string;
  label: string;
  description?: string;
  icon?: IconName;
  trailing?: string;
}

/** Pull-based and paged: the host asks for the rows it is about to show. */
export interface DataSource {
  count: number;
  /** Bump to make the host drop its cached pages. */
  version?: number;
  rows(start: number, end: number): readonly DataRow[] | Promise<readonly DataRow[]>;
}

export interface DataListProps {
  source: DataSource;
  rowHeight?: number;
  onAction?(id: string): void;
  "aria-label": string;
}
/** Virtualized by the host: no remote element per row. Keep `source` stable (memoize it). */
export const DataList = remote<DataListProps>("atomo-data-list");

// ---------------------------------------------------------------------------
// Editors, documents, charts and collections. Types come from the in-realm
// components (type-only imports: nothing of theirs is bundled here); props
// that take elements or functions per item there are data here.

type DataProps<P> = Omit<P, "className">;

/**
 * The host owns the document while the user types and reports changes after
 * `changeDelay` ms (default 150 here); feeding them back as `value` is
 * recognised as an echo, so the cursor never jumps.
 */
export const CodeEditor = remote<DataProps<CodeEditorProps>>("atomo-code-editor");
/** Rendered by the host; links only fire `onLinkClick`. */
export const Markdown = remote<DataProps<MarkdownProps>>("atomo-markdown");
/** `color`s must be design tokens (`var(--color-…)`). */
export const Treemap = remote<DataProps<HierarchyChartProps>>("atomo-treemap");
export const Sunburst = remote<DataProps<HierarchyChartProps>>("atomo-sunburst");
export const DiffView = remote<DataProps<DiffViewProps>>("atomo-diff-view");
export const Toolbar = remote<{ "aria-label": string; children?: ReactNode }>("atomo-toolbar");

const SplitEl = remote<Omit<DataProps<SplitProps>, "children"> & { children?: ReactNode }>("atomo-split");
/** Two resizable regions; the children are its two sides. */
export function Split({ children, ...rest }: DataProps<SplitProps>) {
  const [first, second] = children;
  return createElement(SplitEl, rest, createElement(Part, { key: "first", name: "first" }, first), createElement(Part, { key: "second", name: "second" }, second));
}

const toArray = (keys: Iterable<string> | undefined) => (keys === undefined ? undefined : [...keys]);
const toSet = (fn: ((keys: Set<string>) => void) | undefined) => (fn ? (keys: unknown) => fn(new Set(Array.isArray(keys) ? (keys as string[]) : [])) : undefined);

type KeyArrays<P, K extends keyof P> = Omit<P, K> & { [k in K]?: string[] };

const DataTableEl = remote<KeyArrays<DataProps<DataTableProps>, "selectedKeys"> & { onSelectionChange?(keys: unknown): void }>("atomo-data-table");
/** Rows are data: `{ id, cells: { [columnId]: text | number } }`. */
export function DataTable({ selectedKeys, onSelectionChange, ...rest }: DataProps<DataTableProps>) {
  return createElement(DataTableEl, { ...rest, selectedKeys: toArray(selectedKeys), onSelectionChange: toSet(onSelectionChange) });
}

type RemoteTreeNode = Omit<TreeNode, "trailing" | "children"> & { trailing?: string; children?: RemoteTreeNode[] };
type RemoteTreeProps = Omit<DataProps<TreeProps>, "items"> & { items: ReadonlyArray<RemoteTreeNode> };
const TreeEl = remote<KeyArrays<RemoteTreeProps, "expandedKeys" | "defaultExpandedKeys"> & { onExpandedChange?(keys: unknown): void }>("atomo-tree");
/** `trailing` is text here. */
export function Tree({ expandedKeys, defaultExpandedKeys, onExpandedChange, ...rest }: RemoteTreeProps) {
  return createElement(TreeEl, { ...rest, expandedKeys: toArray(expandedKeys), defaultExpandedKeys: toArray(defaultExpandedKeys), onExpandedChange: toSet(onExpandedChange) });
}

type RemoteListBoxItem = Omit<ListBoxItemData, "trailing"> & { trailing?: string };
type RemoteListBoxProps = Omit<DataProps<ListBoxProps>, "items" | "renderItem"> & { items: ReadonlyArray<RemoteListBoxItem> };
const ListBoxEl = remote<KeyArrays<RemoteListBoxProps, "selectedKeys"> & { onSelectionChange?(keys: unknown): void }>("atomo-list-box");
/** `trailing` is text here, and items render the standard way (no `renderItem`). */
export function ListBox({ selectedKeys, onSelectionChange, ...rest }: RemoteListBoxProps) {
  return createElement(ListBoxEl, { ...rest, selectedKeys: toArray(selectedKeys), onSelectionChange: toSet(onSelectionChange) });
}
