import { describe, expect, it } from "vitest";
import type { TabState, WorkbenchState } from "@atomo/sdk";
import { cycleTarget, insertTab, moveTab, removeTab, sameViewTab } from "./tabs";

const view = (id: string, v = "acme.notes", state?: unknown): TabState => ({ kind: "view", id, view: v, title: id, state });
const base: WorkbenchState = { tabs: [view("a"), view("b"), view("c")], activeTabId: "b", parts: { sidebar: true, inspector: false, panel: false }, locationFocusRequest: 0 };
const ids = (s: WorkbenchState) => s.tabs.map((t) => t.id);

describe("tab strip", () => {
  it("inserts after the active tab and activates unless in the background", () => {
    expect(ids(insertTab(base, view("x")))).toEqual(["a", "b", "x", "c"]);
    expect(insertTab(base, view("x")).activeTabId).toBe("x");
    expect(insertTab(base, view("x"), true).activeTabId).toBe("b");
  });

  it("removes a tab and brings its neighbour forward, never the last tab", () => {
    expect(removeTab(base, "b")).toMatchObject({ activeTabId: "c" });
    expect(removeTab({ ...base, activeTabId: "c" }, "c").activeTabId).toBe("b");
    expect(removeTab(base, "a").activeTabId).toBe("b");
    const one = { ...base, tabs: [view("a")], activeTabId: "a" };
    expect(removeTab(one, "a")).toBe(one);
  });

  it("cycles with wrap-around and moves tabs", () => {
    expect(cycleTarget(base, 1)).toBe("c");
    expect(cycleTarget({ ...base, activeTabId: "c" }, 1)).toBe("a");
    expect(cycleTarget(base, -2)).toBe("c");
    expect(ids(moveTab(base, "a", 9))).toEqual(["b", "c", "a"]);
  });

  it("matches an open plugin tab by view and state", () => {
    expect(sameViewTab(view("a", "acme.notes", { f: 1 }), "acme.notes", undefined)).toBe(true);
    expect(sameViewTab(view("a", "acme.notes", { f: 1 }), "acme.notes", { f: 1 })).toBe(true);
    expect(sameViewTab(view("a", "acme.notes", { f: 1 }), "acme.notes", { f: 2 })).toBe(false);
    expect(sameViewTab(view("a", "acme.other"), "acme.notes", undefined)).toBe(false);
  });
});
