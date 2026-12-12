// Session persistence: which tabs were open, their locations, view modes,
// sort and history, and the state of plugin tabs. Selection and scroll
// position are not restored. Pure, so it can be tested without a shell.

import type { ListingSpec, ResourceAccess, WorkbenchState } from "@atomo/sdk";

export interface SessionLocationTab {
  kind: "location";
  uri: string;
  viewMode: string;
  sort: ListingSpec["sort"];
  direction: ListingSpec["direction"];
  back: string[];
  forward: string[];
}

export interface SessionViewTab {
  kind: "view";
  view: string;
  title: string;
  icon?: string;
  state?: unknown;
  /** The resource the tab was opened on; its grant is not kept. */
  resource?: { uri: string; access: ResourceAccess };
}

export type SessionTab = SessionLocationTab | SessionViewTab;

export interface Session {
  version: 2;
  tabs: SessionTab[];
  activeTab: number;
  parts: WorkbenchState["parts"];
}

const HISTORY_KEPT = 20;
/** Plugin tab state larger than this (as JSON) is not persisted. */
export const MAX_TAB_STATE = 64 * 1024;

function persistableState(state: unknown): unknown {
  if (state === undefined) return undefined;
  try {
    const json = JSON.stringify(state);
    return json !== undefined && json.length <= MAX_TAB_STATE ? (JSON.parse(json) as unknown) : undefined;
  } catch {
    return undefined;
  }
}

export function toSession(state: WorkbenchState): Session {
  return {
    version: 2,
    tabs: state.tabs.map((t): SessionTab =>
      t.kind === "location"
        ? {
            kind: "location",
            uri: t.uri,
            viewMode: t.viewMode,
            sort: t.spec.sort,
            direction: t.spec.direction,
            back: t.back.slice(-HISTORY_KEPT),
            forward: t.forward.slice(0, HISTORY_KEPT),
          }
        : {
            kind: "view",
            view: t.view,
            title: t.title,
            icon: t.icon,
            state: persistableState(t.state),
            ...(t.resource ? { resource: { uri: t.resource.uri, access: t.resource.access } } : {}),
          },
    ),
    activeTab: Math.max(0, state.tabs.findIndex((t) => t.id === state.activeTabId)),
    parts: state.parts,
  };
}

const SORTS = new Set<string>(["name", "size", "modified", "kind"]);

type Raw = Record<string, unknown>;

const isObject = (v: unknown): v is Raw => !!v && typeof v === "object" && !Array.isArray(v);
const strings = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);
const sortOf = (v: unknown): ListingSpec["sort"] => (typeof v === "string" && SORTS.has(v) ? (v as ListingSpec["sort"]) : "name");

function parseLocationTab(t: Raw, uriKey: "uri" | "location"): SessionLocationTab | null {
  const uri = t[uriKey];
  if (typeof uri !== "string" || uri.length === 0) return null;
  return {
    kind: "location",
    uri,
    viewMode: typeof t.viewMode === "string" ? t.viewMode : "",
    sort: sortOf(t.sort),
    direction: t.direction === "desc" ? "desc" : "asc",
    back: strings(t.back),
    forward: strings(t.forward),
  };
}

function parseTab(raw: unknown): SessionTab | null {
  if (!isObject(raw)) return null;
  if (raw.kind === "view") {
    if (typeof raw.view !== "string" || raw.view.length === 0) return null;
    return {
      kind: "view",
      view: raw.view,
      title: typeof raw.title === "string" ? raw.title : raw.view,
      icon: typeof raw.icon === "string" ? raw.icon : undefined,
      state: persistableState(raw.state),
      ...resourceOf(raw.resource),
    };
  }
  return parseLocationTab(raw, "uri");
}

function resourceOf(v: unknown): { resource?: SessionViewTab["resource"] } {
  if (!isObject(v) || typeof v.uri !== "string" || v.uri.length === 0) return {};
  return { resource: { uri: v.uri, access: v.access === "write" ? "write" : "read" } };
}

/**
 * The bottom panel always starts collapsed: the status bar shows activity and
 * opens it, and jobs that need the user ask with a dialog of their own.
 */
function parseParts(v: unknown): WorkbenchState["parts"] {
  const p = isObject(v) ? v : {};
  return { sidebar: p.sidebar !== false, inspector: p.inspector === true, panel: false };
}

const clampIndex = (v: unknown, length: number) => Math.min(Math.max(0, Number(v) || 0), Math.max(0, length - 1));

/**
 * Validate untrusted stored data; null when unusable. Sessions of earlier
 * versions (split panes) become one row of tabs, the active pane's first.
 */
export function parseSession(raw: unknown): Session | null {
  if (!isObject(raw)) return null;
  if (raw.version === 2) {
    const tabs = (Array.isArray(raw.tabs) ? raw.tabs : []).map(parseTab).filter((t): t is SessionTab => t !== null);
    if (tabs.length === 0) return null;
    return { version: 2, tabs, activeTab: clampIndex(raw.activeTab, tabs.length), parts: parseParts(raw.parts) };
  }
  if (raw.version === 1 && Array.isArray(raw.panes)) {
    const panes = raw.panes.filter(isObject);
    const first = clampIndex(raw.activePane, panes.length);
    const ordered = [panes[first], ...panes.filter((_, i) => i !== first)].filter(isObject);
    const tabs: SessionTab[] = [];
    let activeTab = 0;
    for (const [i, pane] of ordered.entries()) {
      const paneTabs = (Array.isArray(pane.tabs) ? pane.tabs : []).filter(isObject).map((t) => parseLocationTab(t, "location"));
      if (i === 0) activeTab = clampIndex(pane.activeTab, paneTabs.length);
      for (const t of paneTabs) if (t) tabs.push(t);
    }
    if (tabs.length === 0) return null;
    return { version: 2, tabs, activeTab: Math.min(activeTab, tabs.length - 1), parts: parseParts(raw.parts) };
  }
  return null;
}
