// The remote-DOM vocabulary: which custom elements a sandboxed plugin may
// render, which properties and events each carries, and how values are
// validated. Pure data, shared by the remote face (`@atomo/ui/remote`, inside
// the sandbox) and the host receiver (the shell), which re-validates
// everything: the sandbox is untrusted.
//
// It lives in TypeScript, not WIT, because the UI vocabulary only exists in
// the webview. Properties are data only: no `className`, no `style`, no raw
// HTML, no URLs. Colors are design tokens (`var(--color-*)`).

export type PropRule =
  | { type: "string"; max?: number }
  | { type: "number"; min?: number; max?: number }
  | { type: "boolean" }
  | { type: "enum"; values: readonly string[] }
  | { type: "icon" }
  | { type: "token" }
  | { type: "nullableString"; max?: number }
  | { type: "items"; item: Readonly<Record<string, PropRule>>; required: readonly string[]; max: number }
  /** A pull-based data source: `{ count, version?, rows: <function handle> }` (DataList). */
  | { type: "source" }
  /** Nested items (`children`), each validated like `items`; bounded in nodes and depth. */
  | { type: "tree"; item: Readonly<Record<string, PropRule>>; required: readonly string[]; maxNodes: number }
  | { type: "strings"; max: number }
  /** Table cells: column ID → text or number. */
  | { type: "cells" }
  | { type: "object"; fields: Readonly<Record<string, PropRule>>; required: readonly string[] };

export interface ElementSpec {
  /** Component name in both faces. */
  readonly name: string;
  readonly props: Readonly<Record<string, PropRule>>;
  /** React callback prop → remote event name. The event's `detail` is the callback's argument. */
  readonly events: Readonly<Record<string, string>>;
  /** Named child containers (`<atomo-part name>`), rendered into props such as `actions`. */
  readonly parts?: readonly string[];
}

const SPACE = { type: "enum", values: ["none", "xs", "s", "m", "l", "xl"] } as const;
const STR = { type: "string" } as const;
const BOOL = { type: "boolean" } as const;
const LABEL = { "aria-label": STR } as const;
const NUM = { type: "number" } as const;
const TOKEN = { type: "token" } as const;
const ICON = { type: "icon" } as const;
/** Documents, sources and diffs: far longer than labels. */
const LONG_TEXT = { type: "string", max: 16 * 1024 * 1024 } as const;
const KEYS = { type: "strings", max: 10_000 } as const;
const SELECTION_MODE = { type: "enum", values: ["none", "single", "multiple"] } as const;
const ACTIONS = { type: "items", item: { id: STR, label: STR, icon: ICON }, required: ["id", "label"], max: 16 } as const;
const SORT = { type: "object", fields: { column: STR, direction: { type: "enum", values: ["asc", "desc"] } }, required: ["column", "direction"] } as const;
const CHART = {
  name: "",
  props: {
    root: { type: "tree", item: { id: STR, label: STR, value: NUM, color: TOKEN, detail: STR }, required: ["id", "label", "value"], maxNodes: 50_000 },
    focusId: STR,
    selectedId: { type: "nullableString" },
    maxDepth: { type: "number", min: 1, max: 12 },
    valueFormat: { type: "enum", values: ["bytes", "number"] },
    ...LABEL,
  },
  events: { onFocusChange: "focuschange", onSelect: "select", onActivate: "activate" },
} as const;

/** Allowlisted elements. Anything else is dropped by the host. */
export const REMOTE_ELEMENTS = {
  "atomo-stack": { name: "Stack", props: { gap: SPACE, padding: SPACE, grow: BOOL, align: { type: "enum", values: ["start", "center", "end", "stretch"] } }, events: {} },
  "atomo-inline": {
    name: "Inline",
    props: {
      gap: SPACE,
      padding: SPACE,
      grow: BOOL,
      wrap: BOOL,
      align: { type: "enum", values: ["start", "center", "end", "baseline", "stretch"] },
      justify: { type: "enum", values: ["start", "center", "end", "between"] },
    },
    events: {},
  },
  // A scrolling region that fills the rest of its flex parent (a sandbox can't style one itself).
  "atomo-scroll-view": { name: "ScrollView", props: { axis: { type: "enum", values: ["y", "x", "both"] } }, events: {} },
  "atomo-text": {
    name: "Text",
    props: {
      size: { type: "enum", values: ["xs", "s", "m", "l"] },
      tone: { type: "enum", values: ["default", "muted", "subtle", "danger", "success", "warning", "accent"] },
      weight: { type: "enum", values: ["regular", "medium", "semibold"] },
      truncate: BOOL,
      mono: BOOL,
      title: STR,
    },
    events: {},
  },
  "atomo-heading": { name: "Heading", props: { level: { type: "number", min: 1, max: 6 } }, events: {} },
  "atomo-code": { name: "Code", props: { block: BOOL }, events: {} },
  // No href: a link only fires an event; the plugin decides what to do (navigate via the API).
  "atomo-link": { name: "Link", props: {}, events: { onPress: "press" } },
  "atomo-badge": { name: "Badge", props: { tone: { type: "enum", values: ["neutral", "accent", "success", "warning", "danger", "info"] } }, events: {} },
  "atomo-icon": { name: "Icon", props: { name: { type: "icon" }, size: { type: "number", min: 8, max: 64 }, color: { type: "token" }, label: STR }, events: {} },
  "atomo-divider": { name: "Divider", props: {}, events: {} },
  "atomo-button": {
    name: "Button",
    props: {
      variant: { type: "enum", values: ["primary", "secondary", "ghost", "danger"] },
      size: { type: "enum", values: ["s", "m"] },
      icon: { type: "icon" },
      isDisabled: BOOL,
      ...LABEL,
    },
    events: { onPress: "press" },
  },
  "atomo-text-field": {
    name: "TextField",
    props: {
      label: STR,
      value: STR,
      defaultValue: STR,
      placeholder: STR,
      description: STR,
      errorMessage: STR,
      isInvalid: BOOL,
      isDisabled: BOOL,
      isReadOnly: BOOL,
      isRequired: BOOL,
      mono: BOOL,
      type: { type: "enum", values: ["text", "search", "url", "email", "number", "password", "tel"] },
      ...LABEL,
    },
    events: { onChange: "change" },
  },
  "atomo-checkbox": { name: "Checkbox", props: { isSelected: BOOL, isIndeterminate: BOOL, isDisabled: BOOL, ...LABEL }, events: { onChange: "change" } },
  "atomo-switch": { name: "Switch", props: { isSelected: BOOL, isDisabled: BOOL, ...LABEL }, events: { onChange: "change" } },
  "atomo-select": {
    name: "Select",
    props: {
      label: STR,
      items: { type: "items", item: { id: STR, label: STR, description: STR }, required: ["id", "label"], max: 1000 },
      selectedKey: { type: "nullableString" },
      isDisabled: BOOL,
      ...LABEL,
    },
    events: { onSelectionChange: "selectionchange" },
  },
  "atomo-banner": {
    name: "Banner",
    props: { tone: { type: "enum", values: ["info", "success", "warning", "danger"] }, title: STR },
    events: { onDismiss: "dismiss" },
    parts: ["actions"],
  },
  "atomo-empty-state": { name: "EmptyState", props: { icon: { type: "icon" }, title: STR, description: STR }, events: {}, parts: ["actions"] },
  "atomo-progress": { name: "Progress", props: { value: { type: "number", min: 0, max: 1 }, label: STR, showValue: BOOL }, events: {} },
  "atomo-spinner": { name: "Spinner", props: { size: { type: "enum", values: ["s", "m", "l"] }, label: STR }, events: {} },
  "atomo-property-list": { name: "PropertyList", props: {}, events: {} },
  "atomo-property": { name: "PropertyList.Item", props: { label: STR }, events: {} },
  "atomo-tabs": { name: "Tabs", props: { selectedKey: STR, ...LABEL }, events: { onSelectionChange: "selectionchange" } },
  "atomo-tab": { name: "Tabs.Item", props: { tabId: STR, title: STR, icon: { type: "icon" } }, events: {} },
  "atomo-disclosure": {
    name: "Disclosure",
    props: { title: STR, defaultExpanded: BOOL, isExpanded: BOOL, variant: { type: "enum", values: ["default", "section"] } },
    events: { onExpandedChange: "expandedchange" },
    parts: ["actions"],
  },
  "atomo-kbd": { name: "Kbd", props: {}, events: {} },
  "atomo-card": { name: "Card", props: { title: STR, description: STR }, events: {}, parts: ["action"] },
  "atomo-data-list": {
    name: "DataList",
    props: { source: { type: "source" }, rowHeight: { type: "number", min: 16, max: 200 }, ...LABEL },
    events: { onAction: "action" },
  },
  "atomo-code-editor": {
    name: "CodeEditor",
    props: {
      value: LONG_TEXT,
      language: { type: "enum", values: ["plain", "markdown"] },
      readOnly: BOOL,
      lineNumbers: BOOL,
      wrap: BOOL,
      revision: NUM,
      changeDelay: { type: "number", min: 0, max: 5000 },
      edit: {
        type: "object",
        fields: { id: NUM, from: { type: "number", min: 0 }, to: { type: "number", min: 0 }, insert: LONG_TEXT, expect: LONG_TEXT, anchor: { type: "number", min: 0 }, head: { type: "number", min: 0 } },
        required: ["id", "from", "to", "insert"],
      },
      ...LABEL,
    },
    events: { onChange: "change", onSave: "save", onSelectionChange: "selectionchange" },
  },
  "atomo-markdown": { name: "Markdown", props: { source: LONG_TEXT, compact: BOOL, maxBlocks: { type: "number", min: 1, max: 100_000 }, ...LABEL }, events: { onLinkClick: "linkclick" } },
  "atomo-treemap": { ...CHART, name: "Treemap" },
  "atomo-sunburst": { ...CHART, name: "Sunburst" },
  "atomo-diff-view": {
    name: "DiffView",
    props: {
      diff: LONG_TEXT,
      mode: { type: "enum", values: ["unified", "split"] },
      hunkActions: ACTIONS,
      lineActions: ACTIONS,
      wrap: BOOL,
      emptyText: STR,
      maxLines: { type: "number", min: 1, max: 200_000 },
      ...LABEL,
    },
    events: { onHunkAction: "hunkaction", onLineAction: "lineaction" },
  },
  "atomo-split": {
    name: "Split",
    props: {
      orientation: { type: "enum", values: ["horizontal", "vertical"] },
      primary: { type: "enum", values: ["start", "end"] },
      size: { type: "number", min: 0, max: 10_000 },
      defaultSize: { type: "number", min: 0, max: 10_000 },
      minSize: { type: "number", min: 0, max: 10_000 },
      maxSize: { type: "number", min: 0, max: 10_000 },
      primaryHidden: BOOL,
      separatorLabel: STR,
    },
    events: { onSizeChange: "sizechange" },
    parts: ["first", "second"],
  },
  "atomo-data-table": {
    name: "DataTable",
    props: {
      columns: { type: "items", item: { id: STR, title: STR, align: { type: "enum", values: ["start", "end"] }, sortable: BOOL }, required: ["id", "title"], max: 64 },
      rows: { type: "items", item: { id: STR, cells: { type: "cells" } }, required: ["id"], max: 20_000 },
      sort: SORT,
      defaultSort: SORT,
      selectionMode: SELECTION_MODE,
      selectedKeys: KEYS,
      empty: STR,
      ...LABEL,
    },
    events: { onSortChange: "sortchange", onSelectionChange: "selectionchange", onRowAction: "rowaction" },
  },
  "atomo-toolbar": { name: "Toolbar", props: { ...LABEL }, events: {} },
  "atomo-tree": {
    name: "Tree",
    props: {
      items: { type: "tree", item: { id: STR, label: STR, icon: ICON, iconColor: TOKEN, trailing: STR }, required: ["id", "label"], maxNodes: 20_000 },
      selectedKey: { type: "nullableString" },
      expandedKeys: KEYS,
      defaultExpandedKeys: KEYS,
      ...LABEL,
    },
    events: { onAction: "action", onExpandedChange: "expandedchange" },
  },
  "atomo-list-box": {
    name: "ListBox",
    props: {
      items: { type: "items", item: { id: STR, label: STR, description: STR, icon: ICON, iconColor: TOKEN, trailing: STR, disabled: BOOL }, required: ["id", "label"], max: 10_000 },
      selectionMode: SELECTION_MODE,
      selectedKeys: KEYS,
      ...LABEL,
    },
    events: { onSelectionChange: "selectionchange", onAction: "action" },
  },
  "atomo-part": { name: "(part)", props: { name: STR }, events: {} },
} as const satisfies Record<string, ElementSpec>;

export type RemoteTag = keyof typeof REMOTE_ELEMENTS;

/** Hosts render dropped (unknown) elements as nothing, keeping tree indices intact. */
export const DROPPED_TAG = "atomo-dropped";
export const PART_TAG = "atomo-part";

/** Longest string property or text node the host accepts (longer is truncated). */
export const MAX_STRING = 10_000;

/** Deepest nesting of a `tree` property. */
const MAX_TREE_DEPTH = 64;

export function elementSpec(tag: string): ElementSpec | undefined {
  return Object.prototype.hasOwnProperty.call(REMOTE_ELEMENTS, tag) ? (REMOTE_ELEMENTS as Record<string, ElementSpec>)[tag] : undefined;
}

/** Validate one value; `undefined` means "drop it". `isHandle` recognises function handles. */
export function checkValue(rule: PropRule, value: unknown, isHandle: (v: unknown) => boolean, iconNames: ReadonlySet<string>): unknown {
  switch (rule.type) {
    case "string":
      return typeof value === "string" ? value.slice(0, rule.max ?? MAX_STRING) : typeof value === "number" ? String(value) : undefined;
    case "nullableString":
      return value === null ? null : typeof value === "string" ? value.slice(0, rule.max ?? MAX_STRING) : undefined;
    case "number":
      if (typeof value !== "number" || !Number.isFinite(value)) return undefined;
      return Math.min(rule.max ?? Infinity, Math.max(rule.min ?? -Infinity, value));
    case "boolean":
      return typeof value === "boolean" ? value : undefined;
    case "enum":
      return typeof value === "string" && rule.values.includes(value) ? value : undefined;
    case "icon":
      return typeof value === "string" && iconNames.has(value) ? value : undefined;
    case "token":
      return typeof value === "string" && /^var\(--color-[a-z0-9-]{1,64}\)$/.test(value) ? value : undefined;
    case "items": {
      if (!Array.isArray(value)) return undefined;
      const out: Record<string, unknown>[] = [];
      for (const raw of value.slice(0, rule.max)) {
        if (!raw || typeof raw !== "object") continue;
        const item: Record<string, unknown> = {};
        for (const [k, r] of Object.entries(rule.item)) {
          const v = checkValue(r, (raw as Record<string, unknown>)[k], isHandle, iconNames);
          if (v !== undefined) item[k] = v;
        }
        if (rule.required.every((k) => item[k] !== undefined)) out.push(item);
      }
      return out;
    }
    case "tree": {
      // `value` may be one root (charts) or a list of roots (Tree items).
      const budget = { nodes: 0 };
      const node = (raw: unknown, depth: number): Record<string, unknown> | undefined => {
        if (!raw || typeof raw !== "object" || depth > MAX_TREE_DEPTH || ++budget.nodes > rule.maxNodes) return undefined;
        const out: Record<string, unknown> = {};
        for (const [k, r] of Object.entries(rule.item)) {
          const v = checkValue(r, (raw as Record<string, unknown>)[k], isHandle, iconNames);
          if (v !== undefined) out[k] = v;
        }
        if (!rule.required.every((k) => out[k] !== undefined)) return undefined;
        const children = (raw as { children?: unknown }).children;
        if (Array.isArray(children)) out.children = children.map((c) => node(c, depth + 1)).filter((c): c is Record<string, unknown> => c !== undefined);
        return out;
      };
      if (Array.isArray(value)) return value.map((v) => node(v, 0)).filter((v) => v !== undefined);
      return node(value, 0);
    }
    case "strings":
      return Array.isArray(value) ? value.filter((v): v is string => typeof v === "string").slice(0, rule.max).map((v) => v.slice(0, MAX_STRING)) : undefined;
    case "cells": {
      if (!value || typeof value !== "object" || Array.isArray(value)) return undefined;
      const out: Record<string, string | number> = {};
      for (const [k, v] of Object.entries(value as Record<string, unknown>).slice(0, 64)) {
        if (k === "__proto__") continue;
        if (typeof v === "string") out[k] = v.slice(0, MAX_STRING);
        else if (typeof v === "number" && Number.isFinite(v)) out[k] = v;
      }
      return out;
    }
    case "object": {
      if (!value || typeof value !== "object" || Array.isArray(value)) return undefined;
      const out: Record<string, unknown> = {};
      for (const [k, r] of Object.entries(rule.fields)) {
        const v = checkValue(r, (value as Record<string, unknown>)[k], isHandle, iconNames);
        if (v !== undefined) out[k] = v;
      }
      return rule.required.every((k) => out[k] !== undefined) ? out : undefined;
    }
    case "source": {
      if (!value || typeof value !== "object") return undefined;
      const o = value as Record<string, unknown>;
      const count = typeof o.count === "number" && Number.isFinite(o.count) ? Math.max(0, Math.min(10_000_000, Math.floor(o.count))) : undefined;
      if (count === undefined || !isHandle(o.rows)) return undefined;
      return { count, version: typeof o.version === "number" ? o.version : 0, rows: o.rows };
    }
  }
}

/** Validated copy of an element's properties; unknown properties are dropped. */
export function sanitizeProps(spec: ElementSpec, raw: unknown, isHandle: (v: unknown) => boolean, iconNames: ReadonlySet<string>): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  if (!raw || typeof raw !== "object") return out;
  for (const [key, value] of Object.entries(raw as Record<string, unknown>)) {
    if (!Object.prototype.hasOwnProperty.call(spec.props, key)) continue;
    const v = checkValue(spec.props[key]!, value, isHandle, iconNames);
    if (v !== undefined) out[key] = v;
  }
  return out;
}

/** True if `event` is one of the element's events. */
export function allowsEvent(spec: ElementSpec, event: string): boolean {
  return Object.values(spec.events).includes(event);
}
