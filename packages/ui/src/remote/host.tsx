// `@atomo/ui/remote-host`: the host face of the remote vocabulary. Renderers
// that turn received remote elements into the real `@atomo/ui` components.
// Every property is re-validated against the spec here (the shell's receiver
// already did once): nothing a sandbox sends is spread into a component, and
// there is no way to pass `className`, `style` or HTML. Event listeners are
// the host's stubs of sandbox functions; they are called with the event's
// value only.

import { memo, useRef, useState, type ComponentType, type ReactNode } from "react";
import type { RemoteReceiverElement, RemoteReceiverNode } from "@remote-dom/core/receivers";
import { renderRemoteNode, useRemoteReceived, type RemoteComponentRendererMap, type RemoteComponentRendererProps } from "@remote-dom/react/host";
import { Badge, Code, Divider, Heading, Kbd, Link, Text, type BadgeProps, type TextProps } from "../atomo/text";
import { Inline, ScrollView, Stack, type InlineProps, type Space, type StackProps } from "../atomo/layout";
import { Button, Checkbox, Select, Switch, TextField, type ButtonProps, type SelectItem } from "../atomo/inputs";
import { Banner, Card, EmptyState, Progress, Spinner, type BannerProps } from "../atomo/feedback";
import { DataTable, Disclosure, PropertyList, Tabs, Toolbar, type DataTableColumn, type DataTableRow, type TableSort } from "../atomo/data";
import { ListBox, Tree, type ListBoxItemData, type TreeNode } from "../atomo/collections";
import { CodeEditor } from "../atomo/editor/CodeEditor";
import type { EditorEdit, EditorSelection } from "../atomo/editor/types";
import { Markdown } from "../atomo/markdown/Markdown";
import { Treemap } from "../atomo/charts/Treemap";
import { Sunburst } from "../atomo/charts/Sunburst";
import type { ChartNode } from "../atomo/charts/hierarchy";
import { DiffView, type DiffAction } from "../atomo/diff/DiffView";
import { Split } from "../atomo/layout";
import { DataList, type DataRow, type DataSource } from "../atomo/dataList";
import { Icon, iconNames, isIconName, type IconName } from "../atomo/icons";
import { DROPPED_TAG, MAX_STRING, PART_TAG, REMOTE_ELEMENTS, sanitizeProps, type ElementSpec, type RemoteTag } from "./spec";

export { REMOTE_ELEMENTS, DROPPED_TAG, PART_TAG } from "./spec";

const ICONS: ReadonlySet<string> = new Set(iconNames);
const isFunction = (v: unknown) => typeof v === "function";

type Listener = (...args: unknown[]) => unknown;

/** Validated props of one element, read through typed accessors. */
class Props {
  constructor(private readonly values: Record<string, unknown>) {}
  str(key: string): string | undefined {
    const v = this.values[key];
    return typeof v === "string" ? v : undefined;
  }
  bool(key: string): boolean | undefined {
    const v = this.values[key];
    return typeof v === "boolean" ? v : undefined;
  }
  num(key: string): number | undefined {
    const v = this.values[key];
    return typeof v === "number" ? v : undefined;
  }
  icon(key: string): IconName | undefined {
    const v = this.str(key);
    return v !== undefined && isIconName(v) ? v : undefined;
  }
  /** A value the spec already restricted to `values`. */
  oneOf<T extends string>(key: string, values: readonly T[]): T | undefined {
    const v = this.str(key);
    return values.find((x) => x === v);
  }
  raw(key: string): unknown {
    return this.values[key];
  }
}

interface Resolved {
  props: Props;
  /** Callback for a React event prop (`onPress`, `onChange`, …), or undefined. */
  on(prop: string): ((value?: unknown) => void) | undefined;
  /** Non-part, non-collection children, rendered. */
  children: ReactNode[];
  /** Rendered contents of `<atomo-part name>` children. */
  parts: Record<string, ReactNode>;
  /** Child elements of a collection tag (PropertyList items, tabs). */
  collection(tag: RemoteTag): Array<{ props: Props; children: ReactNode[] }>;
}

const COLLECTED = new Set<string>(["atomo-property", "atomo-tab"]);

function resolve(spec: ElementSpec, el: RemoteReceiverElement, options: RemoteComponentRendererProps): Resolved {
  const props = new Props(sanitizeProps(spec, el.properties, isFunction, ICONS));
  const listeners = el.eventListeners as Record<string, Listener | undefined>;
  const render = (n: RemoteReceiverNode) => renderRemoteNode(n, options);
  const children: ReactNode[] = [];
  const parts: Record<string, ReactNode[]> = {};
  const collected: RemoteReceiverElement[] = [];
  for (const child of el.children) {
    if (child.type === 1 && child.element === PART_TAG) {
      const name = typeof child.properties.name === "string" ? child.properties.name : "";
      if (spec.parts?.includes(name)) (parts[name] ??= []).push(...child.children.map(render));
    } else if (child.type === 1 && COLLECTED.has(child.element)) {
      collected.push(child);
    } else {
      children.push(render(child));
    }
  }
  return {
    props,
    on(prop) {
      const event = spec.events[prop];
      const listener = event ? listeners[event] : undefined;
      if (typeof listener !== "function") return undefined;
      return (value?: unknown) => {
        void Promise.resolve(listener(value)).catch(() => {});
      };
    },
    children,
    parts: Object.fromEntries(Object.entries(parts).map(([k, v]) => [k, <>{v}</>])),
    collection(tag) {
      const childSpec: ElementSpec = REMOTE_ELEMENTS[tag];
      return collected
        .filter((c) => c.element === tag)
        .map((c) => ({ props: new Props(sanitizeProps(childSpec, c.properties, isFunction, ICONS)), children: c.children.map(render) }));
    },
  };
}

function renderer(tag: RemoteTag, render: (r: Resolved) => ReactNode): ComponentType<RemoteComponentRendererProps> {
  const spec: ElementSpec = REMOTE_ELEMENTS[tag];
  const R = memo(function RemoteRenderer(options: RemoteComponentRendererProps) {
    const el = useRemoteReceived(options.element, options.receiver) ?? options.element;
    return <>{render(resolve(spec, el, options))}</>;
  });
  R.displayName = `Remote(${spec.name})`;
  return R;
}

const SPACES: readonly Space[] = ["none", "xs", "s", "m", "l", "xl"];
const TEXT_SIZES: readonly NonNullable<TextProps["size"]>[] = ["xs", "s", "m", "l"];
const TONES: readonly NonNullable<TextProps["tone"]>[] = ["default", "muted", "subtle", "danger", "success", "warning", "accent"];
const WEIGHTS: readonly NonNullable<TextProps["weight"]>[] = ["regular", "medium", "semibold"];
const BADGE_TONES: readonly NonNullable<BadgeProps["tone"]>[] = ["neutral", "accent", "success", "warning", "danger", "info"];
const BUTTON_VARIANTS: readonly NonNullable<ButtonProps["variant"]>[] = ["primary", "secondary", "ghost", "danger"];
const BANNER_TONES: readonly NonNullable<BannerProps["tone"]>[] = ["info", "success", "warning", "danger"];
const STACK_ALIGN: readonly NonNullable<StackProps["align"]>[] = ["start", "center", "end", "stretch"];
const SCROLL_AXES = ["y", "x", "both"] as const;
const INLINE_ALIGN: readonly NonNullable<InlineProps["align"]>[] = ["start", "center", "end", "baseline", "stretch"];
const INLINE_JUSTIFY: readonly NonNullable<InlineProps["justify"]>[] = ["start", "center", "end", "between"];
const SIZES = ["s", "m"] as const;
const SPINNER_SIZES = ["s", "m", "l"] as const;
const HEADING_LEVELS = [1, 2, 3, 4, 5, 6] as const;

/** Host TextField: local state so typing never waits for the sandbox; remote `value` changes still win. */
function HostTextField({ r }: { r: Resolved }) {
  const p = r.props;
  const remote = p.str("value");
  const [local, setLocal] = useState(remote ?? p.str("defaultValue") ?? "");
  const last = useRef(remote);
  if (remote !== undefined && remote !== last.current) {
    last.current = remote;
    if (remote !== local) setLocal(remote);
  }
  const onChange = r.on("onChange");
  return (
    <TextField
      label={p.str("label")}
      value={local}
      onChange={(v) => {
        setLocal(v);
        onChange?.(v);
      }}
      placeholder={p.str("placeholder")}
      description={p.str("description")}
      errorMessage={p.str("errorMessage")}
      isInvalid={p.bool("isInvalid")}
      isDisabled={p.bool("isDisabled")}
      isReadOnly={p.bool("isReadOnly")}
      isRequired={p.bool("isRequired")}
      type={p.str("type")}
      mono={p.bool("mono")}
      aria-label={p.str("aria-label")}
    />
  );
}

/** Rows from a sandbox are data to validate like any property. */
export function sanitizeRows(rows: unknown, max: number): DataRow[] {
  if (!Array.isArray(rows)) return [];
  const out: DataRow[] = [];
  for (const r of rows.slice(0, max)) {
    if (!r || typeof r !== "object") continue;
    const o = r as Record<string, unknown>;
    if (typeof o.id !== "string" && typeof o.id !== "number") continue;
    out.push({
      id: String(o.id).slice(0, 512),
      label: typeof o.label === "string" ? o.label.slice(0, MAX_STRING) : "",
      description: typeof o.description === "string" ? o.description.slice(0, MAX_STRING) : undefined,
      icon: typeof o.icon === "string" && isIconName(o.icon) ? o.icon : undefined,
      trailing: typeof o.trailing === "string" ? o.trailing.slice(0, 256) : undefined,
    });
  }
  return out;
}

interface RawSource {
  count: number;
  version: number;
  rows: Listener;
}

function isRawSource(v: unknown): v is RawSource {
  if (!v || typeof v !== "object") return false;
  const o = v as Record<string, unknown>;
  return typeof o.count === "number" && typeof o.version === "number" && typeof o.rows === "function";
}

function HostDataList({ r }: { r: Resolved }) {
  const raw = r.props.raw("source");
  const cache = useRef<{ rows: Listener; version: number; source: DataSource } | null>(null);
  if (!isRawSource(raw)) return null;
  const c = cache.current;
  if (!c || c.rows !== raw.rows || c.version !== raw.version || c.source.count !== raw.count) {
    const rows = raw.rows;
    cache.current = {
      rows,
      version: raw.version,
      source: { count: raw.count, version: raw.version, rows: async (start: number, end: number) => sanitizeRows(await rows(start, end), end - start) },
    };
  }
  const onAction = r.on("onAction");
  return (
    <DataList
      source={cache.current!.source}
      rowHeight={r.props.num("rowHeight")}
      aria-label={r.props.str("aria-label") ?? "List"}
      onAction={onAction ? (id: string) => onAction(id) : undefined}
    />
  );
}

/** Remote code editors report changes after this many ms unless the plugin says otherwise. */
const REMOTE_CHANGE_DELAY = 150;

function editOf(raw: unknown): EditorEdit | undefined {
  if (!raw || typeof raw !== "object") return undefined;
  const e = raw as Record<string, unknown>;
  const num = (v: unknown) => (typeof v === "number" ? v : undefined);
  const id = num(e.id);
  const from = num(e.from);
  const to = num(e.to);
  if (id === undefined || from === undefined || to === undefined || typeof e.insert !== "string") return undefined;
  return {
    id,
    from,
    to,
    insert: e.insert,
    ...(typeof e.expect === "string" ? { expect: e.expect } : {}),
    ...(num(e.anchor) !== undefined ? { anchor: num(e.anchor) } : {}),
    ...(num(e.head) !== undefined ? { head: num(e.head) } : {}),
  };
}

// Values below were validated against the spec (`sanitizeProps`); these casts
// only name the shapes the spec guarantees.
const chartRoot = (v: unknown): ChartNode | null => (v && typeof v === "object" && !Array.isArray(v) ? (v as ChartNode) : null);
const asArray = <T,>(v: unknown): T[] => (Array.isArray(v) ? (v as T[]) : []);
const keys = (v: unknown): string[] | undefined => (Array.isArray(v) ? (v as string[]) : undefined);
const sortOf = (v: unknown): TableSort | undefined => (v && typeof v === "object" ? (v as TableSort) : undefined);

function chart(r: Resolved) {
  const p = r.props;
  const onFocusChange = r.on("onFocusChange");
  const onSelect = r.on("onSelect");
  const onActivate = r.on("onActivate");
  const selected = p.raw("selectedId");
  return {
    focusId: p.str("focusId"),
    selectedId: typeof selected === "string" ? selected : selected === null ? null : undefined,
    maxDepth: p.num("maxDepth"),
    valueFormat: p.oneOf("valueFormat", ["bytes", "number"] as const),
    "aria-label": p.str("aria-label") ?? "Chart",
    onFocusChange: onFocusChange ? (id: string) => onFocusChange(id) : undefined,
    onSelect: onSelect ? (id: string) => onSelect(id) : undefined,
    onActivate: onActivate ? (id: string) => onActivate(id) : undefined,
    className: "min-h-0 flex-1",
  };
}

function isSelectItems(v: unknown): v is SelectItem[] {
  return Array.isArray(v) && v.every((i) => !!i && typeof i === "object" && typeof (i as SelectItem).id === "string" && typeof (i as SelectItem).label === "string");
}

/** Tag → renderer for every allowlisted element, plus the inert stand-in for dropped ones. */
export function createHostComponents(): RemoteComponentRendererMap {
  const map: RemoteComponentRendererMap = new Map();
  const add = (tag: RemoteTag, render: (r: Resolved) => ReactNode) => map.set(tag, renderer(tag, render));

  add("atomo-stack", ({ props: p, children }) => (
    <Stack gap={p.oneOf("gap", SPACES)} padding={p.oneOf("padding", SPACES)} grow={p.bool("grow")} align={p.oneOf("align", STACK_ALIGN)}>
      {children}
    </Stack>
  ));
  add("atomo-scroll-view", ({ props: p, children }) => (
    <ScrollView axis={p.oneOf("axis", SCROLL_AXES)} className="flex-1">
      {children}
    </ScrollView>
  ));
  add("atomo-inline", ({ props: p, children }) => (
    <Inline
      gap={p.oneOf("gap", SPACES)}
      padding={p.oneOf("padding", SPACES)}
      grow={p.bool("grow")}
      wrap={p.bool("wrap")}
      align={p.oneOf("align", INLINE_ALIGN)}
      justify={p.oneOf("justify", INLINE_JUSTIFY)}
    >
      {children}
    </Inline>
  ));
  add("atomo-text", ({ props: p, children }) => (
    <Text size={p.oneOf("size", TEXT_SIZES)} tone={p.oneOf("tone", TONES)} weight={p.oneOf("weight", WEIGHTS)} truncate={p.bool("truncate")} mono={p.bool("mono")} title={p.str("title")}>
      {children}
    </Text>
  ));
  add("atomo-heading", ({ props: p, children }) => {
    const level = HEADING_LEVELS.find((l) => l === Math.round(p.num("level") ?? 3)) ?? 3;
    return <Heading level={level}>{children}</Heading>;
  });
  add("atomo-code", ({ props: p, children }) => <Code block={p.bool("block")}>{children}</Code>);
  add("atomo-link", (r) => {
    const onPress = r.on("onPress");
    return <Link onPress={onPress ? () => onPress() : undefined}>{r.children}</Link>;
  });
  add("atomo-badge", ({ props: p, children }) => <Badge tone={p.oneOf("tone", BADGE_TONES)}>{children}</Badge>);
  add("atomo-icon", ({ props: p }) => {
    const name = p.icon("name");
    return name ? <Icon name={name} size={p.num("size")} color={p.str("color")} title={p.str("label")} /> : null;
  });
  add("atomo-divider", () => <Divider />);
  add("atomo-kbd", ({ children }) => <Kbd>{children}</Kbd>);
  add("atomo-button", (r) => {
    const p = r.props;
    const onPress = r.on("onPress");
    return (
      <Button
        variant={p.oneOf("variant", BUTTON_VARIANTS)}
        size={p.oneOf("size", SIZES)}
        icon={p.icon("icon")}
        isDisabled={p.bool("isDisabled")}
        aria-label={p.str("aria-label")}
        onPress={onPress ? () => onPress() : undefined}
      >
        {r.children}
      </Button>
    );
  });
  add("atomo-text-field", (r) => <HostTextField r={r} />);
  add("atomo-checkbox", (r) => {
    const p = r.props;
    const onChange = r.on("onChange");
    return (
      <Checkbox
        isSelected={p.bool("isSelected")}
        isIndeterminate={p.bool("isIndeterminate")}
        isDisabled={p.bool("isDisabled")}
        aria-label={p.str("aria-label")}
        onChange={onChange ? (v: boolean) => onChange(v) : undefined}
      >
        {r.children.length ? r.children : undefined}
      </Checkbox>
    );
  });
  add("atomo-switch", (r) => {
    const p = r.props;
    const onChange = r.on("onChange");
    return (
      <Switch isSelected={p.bool("isSelected")} isDisabled={p.bool("isDisabled")} aria-label={p.str("aria-label")} onChange={onChange ? (v: boolean) => onChange(v) : undefined}>
        {r.children.length ? r.children : undefined}
      </Switch>
    );
  });
  add("atomo-select", (r) => {
    const p = r.props;
    const onChange = r.on("onSelectionChange");
    const items = p.raw("items");
    const selected = p.raw("selectedKey");
    return (
      <Select
        label={p.str("label")}
        items={isSelectItems(items) ? items : []}
        selectedKey={typeof selected === "string" ? selected : null}
        isDisabled={p.bool("isDisabled")}
        aria-label={p.str("aria-label")}
        onSelectionChange={(id: string) => onChange?.(id)}
      />
    );
  });
  add("atomo-banner", (r) => {
    const onDismiss = r.on("onDismiss");
    return (
      <Banner tone={r.props.oneOf("tone", BANNER_TONES)} title={r.props.str("title")} actions={r.parts.actions} onDismiss={onDismiss ? () => onDismiss() : undefined}>
        {r.children.length ? r.children : undefined}
      </Banner>
    );
  });
  add("atomo-empty-state", ({ props: p, parts }) => <EmptyState icon={p.icon("icon")} title={p.str("title") ?? ""} description={p.str("description")} actions={parts.actions} />);
  add("atomo-progress", ({ props: p }) => <Progress value={p.num("value")} label={p.str("label")} showValue={p.bool("showValue")} />);
  add("atomo-spinner", ({ props: p }) => <Spinner size={p.oneOf("size", SPINNER_SIZES)} label={p.str("label")} />);
  add("atomo-property-list", (r) => (
    <PropertyList items={r.collection("atomo-property").map((it, i) => ({ id: String(i), label: it.props.str("label") ?? "", value: <>{it.children}</> }))} />
  ));
  add("atomo-property", () => null);
  add("atomo-tabs", (r) => {
    const onChange = r.on("onSelectionChange");
    const tabs = r.collection("atomo-tab").flatMap((t) => {
      const id = t.props.str("tabId");
      return id === undefined ? [] : [{ id, title: t.props.str("title") ?? "", icon: t.props.icon("icon"), content: <>{t.children}</> }];
    });
    return <Tabs items={tabs} selectedKey={r.props.str("selectedKey")} onSelectionChange={onChange ? (id: string) => onChange(id) : undefined} aria-label={r.props.str("aria-label")} />;
  });
  add("atomo-tab", () => null);
  add("atomo-disclosure", (r) => {
    const p = r.props;
    const onChange = r.on("onExpandedChange");
    return (
      <Disclosure
        title={p.str("title") ?? ""}
        defaultExpanded={p.bool("defaultExpanded")}
        isExpanded={p.bool("isExpanded")}
        variant={p.oneOf("variant", ["default", "section"] as const)}
        actions={r.parts.actions}
        onExpandedChange={onChange ? (v: boolean) => onChange(v) : undefined}
      >
        {r.children}
      </Disclosure>
    );
  });
  add("atomo-card", (r) => (
    <Card title={r.props.str("title")} description={r.props.str("description")} action={r.parts.action}>
      {r.children.length ? r.children : undefined}
    </Card>
  ));
  add("atomo-data-list", (r) => <HostDataList r={r} />);
  add("atomo-code-editor", (r) => {
    const p = r.props;
    const onChange = r.on("onChange");
    const onSave = r.on("onSave");
    const onSelection = r.on("onSelectionChange");
    return (
      <CodeEditor
        value={p.str("value") ?? ""}
        language={p.oneOf("language", ["plain", "markdown"] as const)}
        readOnly={p.bool("readOnly")}
        lineNumbers={p.bool("lineNumbers")}
        wrap={p.bool("wrap")}
        revision={p.num("revision")}
        changeDelay={p.num("changeDelay") ?? REMOTE_CHANGE_DELAY}
        aria-label={p.str("aria-label") ?? "Editor"}
        onChange={onChange ? (v: string) => onChange(v) : undefined}
        onSave={onSave ? (v: string) => onSave(v) : undefined}
        edit={editOf(p.raw("edit"))}
        onSelectionChange={onSelection ? (s: EditorSelection) => onSelection({ anchor: s.anchor, head: s.head }) : undefined}
      />
    );
  });
  add("atomo-markdown", (r) => {
    const onLink = r.on("onLinkClick");
    return (
      <Markdown
        source={r.props.str("source") ?? ""}
        compact={r.props.bool("compact")}
        maxBlocks={r.props.num("maxBlocks")}
        aria-label={r.props.str("aria-label")}
        onLinkClick={onLink ? (href: string) => onLink(href) : undefined}
        className="flex-1"
      />
    );
  });
  add("atomo-treemap", (r) => {
    const root = chartRoot(r.props.raw("root"));
    return root ? <Treemap root={root} {...chart(r)} /> : null;
  });
  add("atomo-sunburst", (r) => {
    const root = chartRoot(r.props.raw("root"));
    return root ? <Sunburst root={root} {...chart(r)} /> : null;
  });
  add("atomo-diff-view", (r) => {
    const p = r.props;
    const onHunk = r.on("onHunkAction");
    const onLine = r.on("onLineAction");
    return (
      <DiffView
        diff={p.str("diff") ?? ""}
        mode={p.oneOf("mode", ["unified", "split"] as const)}
        hunkActions={asArray<DiffAction>(p.raw("hunkActions"))}
        lineActions={asArray<DiffAction>(p.raw("lineActions"))}
        wrap={p.bool("wrap")}
        emptyText={p.str("emptyText")}
        maxLines={p.num("maxLines")}
        aria-label={p.str("aria-label") ?? "Changes"}
        onHunkAction={onHunk ? (e) => onHunk({ ...e }) : undefined}
        onLineAction={onLine ? (e) => onLine({ ...e, lines: [...e.lines] }) : undefined}
      />
    );
  });
  add("atomo-split", (r) => {
    const p = r.props;
    const onSize = r.on("onSizeChange");
    return (
      <Split
        orientation={p.oneOf("orientation", ["horizontal", "vertical"] as const)}
        primary={p.oneOf("primary", ["start", "end"] as const)}
        size={p.num("size")}
        defaultSize={p.num("defaultSize")}
        minSize={p.num("minSize")}
        maxSize={p.num("maxSize")}
        primaryHidden={p.bool("primaryHidden")}
        separatorLabel={p.str("separatorLabel")}
        onSizeChange={onSize ? (px: number) => onSize(px) : undefined}
        className="flex-1"
      >
        {[r.parts.first ?? null, r.parts.second ?? null]}
      </Split>
    );
  });
  add("atomo-data-table", (r) => {
    const p = r.props;
    const onSort = r.on("onSortChange");
    const onSelection = r.on("onSelectionChange");
    const onRow = r.on("onRowAction");
    const mode = p.oneOf("selectionMode", ["none", "single", "multiple"] as const);
    return (
      <DataTable
        columns={asArray<DataTableColumn>(p.raw("columns"))}
        rows={asArray<DataTableRow>(p.raw("rows")).map((row) => ({ id: row.id, cells: row.cells ?? {} }))}
        sort={p.raw("sort") === undefined ? undefined : (sortOf(p.raw("sort")) ?? null)}
        defaultSort={sortOf(p.raw("defaultSort"))}
        selectionMode={mode}
        selectedKeys={keys(p.raw("selectedKeys"))}
        empty={p.str("empty")}
        aria-label={p.str("aria-label") ?? "Table"}
        onSortChange={onSort ? (sort: TableSort) => onSort({ ...sort }) : undefined}
        onSelectionChange={onSelection ? (selected: Set<string>) => onSelection([...selected]) : undefined}
        onRowAction={onRow ? (id: string) => onRow(id) : undefined}
      />
    );
  });
  add("atomo-toolbar", (r) => <Toolbar aria-label={r.props.str("aria-label") ?? "Toolbar"}>{r.children}</Toolbar>);
  add("atomo-tree", (r) => {
    const p = r.props;
    const onAction = r.on("onAction");
    const onExpanded = r.on("onExpandedChange");
    const selected = p.raw("selectedKey");
    return (
      <Tree
        items={asArray<TreeNode>(p.raw("items"))}
        selectedKey={typeof selected === "string" ? selected : null}
        expandedKeys={keys(p.raw("expandedKeys"))}
        defaultExpandedKeys={keys(p.raw("defaultExpandedKeys"))}
        aria-label={p.str("aria-label") ?? "Tree"}
        onAction={onAction ? (id: string) => onAction(id) : undefined}
        onExpandedChange={onExpanded ? (expanded: Set<string>) => onExpanded([...expanded]) : undefined}
      />
    );
  });
  add("atomo-list-box", (r) => {
    const p = r.props;
    const onSelection = r.on("onSelectionChange");
    const onAction = r.on("onAction");
    return (
      <ListBox
        items={asArray<ListBoxItemData>(p.raw("items"))}
        selectionMode={p.oneOf("selectionMode", ["none", "single", "multiple"] as const)}
        selectedKeys={keys(p.raw("selectedKeys"))}
        aria-label={p.str("aria-label") ?? "List"}
        onSelectionChange={onSelection ? (selected: Set<string>) => onSelection([...selected]) : undefined}
        onAction={onAction ? (id: string) => onAction(id) : undefined}
      />
    );
  });
  add("atomo-part", () => null);
  map.set(DROPPED_TAG, () => null);
  return map;
}

