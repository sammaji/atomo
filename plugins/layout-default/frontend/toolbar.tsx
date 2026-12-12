// Toolbar components this layout contributes (toolbarItems with
// `component: true`): the path bar, the view-mode switch and the filter.

import { useEffect, useRef, useState } from "react";
import {
  breadcrumbs,
  displayUri,
  parseLocationInput,
  usePluginContext,
  useRegistry,
  useWorkbench,
  type LocationViewContribution,
  type ViewProps,
  type WorkbenchState,
} from "@atomo/sdk";
import { Icon, SearchField, SegmentedControl, cn } from "@atomo/ui";

type Front = { kind: "location"; uri: string; viewMode: string; filter: string; tabId: string } | { kind: "view"; title: string; icon: string } | null;

function selectFront(s: WorkbenchState): Front {
  const t = s.tabs.find((x) => x.id === s.activeTabId);
  if (!t) return null;
  if (t.kind === "view") return { kind: "view", title: t.title, icon: t.icon ?? "plugin" };
  return { kind: "location", uri: t.uri, viewMode: t.viewMode, filter: t.spec.filter, tabId: t.id };
}

function sameFront(a: Front, b: Front): boolean {
  if (a === b) return true;
  if (!a || !b || a.kind !== b.kind) return false;
  if (a.kind === "view" && b.kind === "view") return a.title === b.title && a.icon === b.icon;
  if (a.kind === "location" && b.kind === "location") return a.uri === b.uri && a.viewMode === b.viewMode && a.filter === b.filter && a.tabId === b.tabId;
  return false;
}

const useFront = () => useWorkbench(selectFront, sameFront);

const FIELD = "flex h-7 min-w-0 items-center rounded-md border bg-background shadow-xs";

/** Breadcrumbs; click the empty area or press ⌘L to type a location. */
export function PathBar(_: ViewProps) {
  const ctx = usePluginContext();
  const front = useFront();
  const focusRequest = useWorkbench((s) => s.locationFocusRequest);
  const [editing, setEditing] = useState(false);
  const [text, setText] = useState("");
  const input = useRef<HTMLInputElement>(null);
  const location = front?.kind === "location" ? front.uri : "";

  const startEditing = () => {
    setText(location ? displayUri(location) : "");
    setEditing(true);
  };
  useEffect(() => {
    if (focusRequest > 0) startEditing();
    // Only when a new focus request arrives.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focusRequest]);
  useEffect(() => {
    if (!editing) return;
    input.current?.focus();
    input.current?.select();
  }, [editing]);

  const stopEditing = () => {
    setEditing(false);
    ctx.workbench.activePane()?.focus();
  };
  const submit = () => {
    const uri = parseLocationInput(text, ctx.env.homeUri);
    if (uri) void ctx.workbench.navigate(uri);
    stopEditing();
  };

  if (editing) {
    return (
      <div className={cn(FIELD, "gap-2 border-ring px-2 ring-[3px] ring-ring/30")}>
        <Icon name="search" size={14} className="text-muted-foreground" />
        <input
          ref={input}
          aria-label="Location"
          spellCheck={false}
          autoComplete="off"
          className="h-full min-w-0 flex-1 bg-transparent font-mono text-xs outline-none"
          value={text}
          placeholder="Type a path or URI"
          onChange={(e) => setText(e.target.value)}
          onBlur={() => setEditing(false)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              submit();
            } else if (e.key === "Escape") {
              e.preventDefault();
              stopEditing();
            }
          }}
        />
      </div>
    );
  }

  if (front?.kind === "view") {
    return (
      <div className={cn(FIELD, "gap-2 px-2.5 font-medium")} onClick={startEditing} title="Click to go to a location (⌘L)">
        <Icon name={front.icon} size={14} className="text-muted-foreground" />
        <span className="truncate">{front.title}</span>
      </div>
    );
  }

  const home = ctx.env.homeUri;
  const crumbs = breadcrumbs(location);
  // Everything above the home folder collapses into a "Home" crumb, like file managers do.
  const homeIndex = crumbs.findIndex((c) => c.uri === home || c.uri === `${home.replace(/\/$/, "")}/`);
  const shown = homeIndex > 0 ? [{ label: "Home", uri: crumbs[homeIndex]!.uri, home: true }, ...crumbs.slice(homeIndex + 1)] : crumbs;
  return (
    <nav aria-label="Location" className={cn(FIELD, "cursor-text overflow-hidden px-1")} onClick={(e) => e.target === e.currentTarget && startEditing()} title="Click to type a location (⌘L)">
      {shown.map((c, i) => {
        const last = i === shown.length - 1;
        return (
          <span key={c.uri} className={cn("flex min-w-0 items-center", last ? "shrink-0" : "shrink")}>
            {i > 0 && <Icon name="chevron-right" size={12} className="shrink-0 text-muted-foreground/60" />}
            <button
              type="button"
              aria-current={last ? "location" : undefined}
              className={cn(
                "flex h-5 max-w-56 min-w-0 items-center gap-1 rounded-sm px-1.5 text-sm outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50",
                last ? "font-semibold text-foreground" : "text-muted-foreground hover:text-foreground",
              )}
              onClick={() => (last ? startEditing() : void ctx.workbench.navigate(c.uri))}
              onContextMenu={(e) => {
                e.preventDefault();
                startEditing();
              }}
            >
              {"home" in c && <Icon name="home" size={13} />}
              <span className="truncate">{c.label}</span>
            </button>
          </span>
        );
      })}
      <span className="min-w-4 flex-1 self-stretch" onClick={startEditing} />
    </nav>
  );
}

const selectLocationViews = (s: { contributions: Record<string, ReadonlyArray<{ value: unknown }>> }) =>
  (s.contributions["atomo.workbench/locationViews"] ?? [])
    .flatMap((c) => (Array.isArray(c.value) ? (c.value as LocationViewContribution[]) : []))
    .sort((a, b) => (a.order ?? 1000) - (b.order ?? 1000));

/** A segmented control with one icon per location view. */
export function ViewModeSwitch(_: ViewProps) {
  const ctx = usePluginContext();
  const front = useFront();
  const views = useRegistry(selectLocationViews, (a, b) => a.length === b.length && a.every((v, i) => v.id === b[i]!.id));
  if (views.length < 2 || front?.kind !== "location") return null;
  return (
    <SegmentedControl
      aria-label="View mode"
      iconOnly
      items={views.map((v) => ({ id: v.id, label: `View as ${v.title}`, icon: v.icon ?? "list" }))}
      selectedKey={front.viewMode}
      onSelectionChange={(id) => void ctx.commands.execute("atomo.workbench.setViewMode", { mode: id }, { source: "toolbar" })}
    />
  );
}

/** Type-to-filter on the active tab (`ListingSpec.filter`, applied in Rust). */
export function FilterField(_: ViewProps) {
  const ctx = usePluginContext();
  const front = useFront();
  const location = front?.kind === "location" ? front : null;
  const [value, setValue] = useState(location?.filter ?? "");
  useEffect(() => setValue(location?.filter ?? ""), [location?.tabId, location?.uri, location?.filter]);
  if (!location) return null;
  const apply = (v: string) => {
    setValue(v);
    ctx.workbench.activePane()?.setSpec({ filter: v });
  };
  return (
    <SearchField
      aria-label="Filter this folder"
      placeholder="Filter"
      value={value}
      onChange={apply}
      onClear={() => apply("")}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.preventDefault();
          apply("");
          ctx.workbench.activePane()?.focus();
        } else if (e.key === "ArrowDown" || e.key === "Enter") {
          e.preventDefault();
          ctx.workbench.activePane()?.focus();
        }
      }}
    />
  );
}
