import { describe, expect, it } from "vitest";
import { emptySelection, type WorkbenchState } from "@atomo/sdk";
import { MAX_TAB_STATE, parseSession, toSession } from "./session";

const spec = { sort: "size" as const, direction: "desc" as const, directoriesFirst: true, showHidden: false, filter: "x" };
const state: WorkbenchState = {
  tabs: [
    { kind: "location", id: "t1", uri: "file:///a/", title: "a", viewMode: "atomo.view-list", spec, back: [], forward: [], selection: emptySelection },
    { kind: "location", id: "t2", uri: "file:///b/", title: "b", viewMode: "atomo.view-grid", spec, back: ["file:///a/"], forward: [], selection: emptySelection },
    { kind: "view", id: "t3", view: "acme.notes", title: "Notes", icon: "pencil", state: { file: "file:///n.md" } },
  ],
  activeTabId: "t2",
  parts: { sidebar: false, inspector: true, panel: false },
  locationFocusRequest: 3,
};

describe("session", () => {
  it("round-trips location and plugin tabs (not filters or selection)", () => {
    const s = parseSession(JSON.parse(JSON.stringify(toSession(state))))!;
    expect(s.activeTab).toBe(1);
    expect(s.tabs[1]).toEqual({ kind: "location", uri: "file:///b/", viewMode: "atomo.view-grid", sort: "size", direction: "desc", back: ["file:///a/"], forward: [] });
    expect(s.tabs[2]).toEqual({ kind: "view", view: "acme.notes", title: "Notes", icon: "pencil", state: { file: "file:///n.md" } });
    expect(s.parts).toEqual({ sidebar: false, inspector: true, panel: false });
  });

  it("restores the bottom panel collapsed even if it was open", () => {
    const open: WorkbenchState = { ...state, parts: { sidebar: true, inspector: false, panel: true } };
    expect(parseSession(JSON.parse(JSON.stringify(toSession(open))))!.parts).toEqual({ sidebar: true, inspector: false, panel: false });
    expect(parseSession({ version: 2, tabs: [{ kind: "location", uri: "file:///x/" }], parts: { panel: true } })!.parts.panel).toBe(false);
  });

  it("drops plugin tab state that is too large to persist", () => {
    const big: WorkbenchState = { ...state, tabs: [{ kind: "view", id: "v", view: "acme.notes", title: "N", state: "x".repeat(MAX_TAB_STATE + 1) }], activeTabId: "v" };
    expect(toSession(big).tabs[0]).toMatchObject({ kind: "view", state: undefined });
  });

  it("rejects or repairs untrusted stored data", () => {
    expect(parseSession(null)).toBeNull();
    expect(parseSession({ version: 3, tabs: [] })).toBeNull();
    expect(parseSession({ version: 2, tabs: [{ kind: "view" }, { nope: 1 }] })).toBeNull();
    const repaired = parseSession({ version: 2, tabs: [{ kind: "location", uri: "file:///x/", sort: "evil", back: [1, "file:///y/"] }, { kind: "view", view: "a.b", state: 5 }], activeTab: 9 })!;
    expect(repaired.tabs[0]).toMatchObject({ sort: "name", direction: "asc", back: ["file:///y/"] });
    expect(repaired.tabs[1]).toEqual({ kind: "view", view: "a.b", title: "a.b", icon: undefined, state: 5 });
    expect(repaired.activeTab).toBe(1);
  });

  it("migrates split-pane sessions into one row of tabs, active pane first", () => {
    const v1 = {
      version: 1,
      panes: [{ tabs: [{ location: "file:///a/" }], activeTab: 0 }, { tabs: [{ location: "file:///b/" }, { location: "file:///c/" }], activeTab: 1 }],
      activePane: 1,
      split: "horizontal",
      parts: { sidebar: true },
    };
    const s = parseSession(v1)!;
    expect(s.tabs.map((t) => (t.kind === "location" ? t.uri : t.view))).toEqual(["file:///b/", "file:///c/", "file:///a/"]);
    expect(s.activeTab).toBe(1);
  });

  it("keeps a tab's resource but never its grant", () => {
    const withResource: WorkbenchState = {
      ...state,
      tabs: [{ kind: "view", id: "t9", view: "acme.edit", title: "a.md", resource: { uri: "file:///a.md", access: "write", granted: true } }],
      activeTabId: "t9",
    };
    const saved = toSession(withResource);
    expect(saved.tabs[0]).toMatchObject({ resource: { uri: "file:///a.md", access: "write" } });
    expect(JSON.stringify(saved)).not.toContain("granted");
    const parsed = parseSession(JSON.parse(JSON.stringify(saved)))!;
    expect(parsed.tabs[0]).toMatchObject({ resource: { uri: "file:///a.md", access: "write" } });
    expect(parseSession({ version: 2, tabs: [{ kind: "view", view: "a.b", resource: { uri: "file:///x", access: "everything" } }] })!.tabs[0]).toMatchObject({ resource: { access: "read" } });
  });
});
