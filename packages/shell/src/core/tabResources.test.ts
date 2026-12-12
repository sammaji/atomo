import { describe, expect, it, vi } from "vitest";
import type { OpenTabOptions, TabResource, TabState, WorkbenchService, WorkbenchState } from "@atomo/sdk";
import { Emitter } from "./emitter";
import { InvocationTracker } from "./invocations";
import type { KernelPort } from "./kernelPort";
import { TabResourceService } from "./tabResources";

function fakeModel() {
  const changed = new Emitter<WorkbenchState>();
  let state: WorkbenchState = { tabs: [], activeTabId: "", parts: { sidebar: true, inspector: false, panel: false }, locationFocusRequest: 0 };
  let next = 1;
  const set = (tabs: TabState[]) => {
    state = { ...state, tabs };
    changed.emit(state);
  };
  const model = {
    getState: () => state,
    onDidChange: (l: (s: WorkbenchState) => void) => changed.on(l),
    openTab(options?: OpenTabOptions) {
      const o = options as { view: string; resource?: { uri: string; access: TabResource["access"] } };
      const existing = state.tabs.find((t) => t.kind === "view" && t.resource?.uri === o.resource?.uri);
      if (existing) return existing.id;
      const id = `t${next++}`;
      set([...state.tabs, { kind: "view", id, view: o.view, title: "T", ...(o.resource ? { resource: { ...o.resource, granted: false } } : {}) }]);
      return id;
    },
    setTabResource: (tabId: string, resource: TabResource) => set(state.tabs.map((t) => (t.id === tabId && t.kind === "view" ? { ...t, resource } : t))),
    closeTab: (tabId: string) => set(state.tabs.filter((t) => t.id !== tabId)),
  } as unknown as WorkbenchService;
  return { model, changed };
}

function setup() {
  const { model, changed } = fakeModel();
  let grant = 0;
  const kernel: KernelPort = {
    call: vi.fn(async (method: string) => (method === "broker.openResource" ? { grantId: `r${++grant}` } : null)) as KernelPort["call"],
    stream: vi.fn() as KernelPort["stream"],
  };
  const invocations = new InvocationTracker();
  const service = new TabResourceService({ kernel, invocations, workbench: () => model, onWorkbenchChange: (l) => changed.on(() => l()) });
  return { model, kernel, invocations, service };
}

const resourceOf = (model: WorkbenchService, id: string) => {
  const t = model.getState().tabs.find((x) => x.id === id);
  return t?.kind === "view" ? t.resource : undefined;
};

describe("tab resources", () => {
  it("refuse a resource outside a live invocation of that plugin", () => {
    const { service, invocations, kernel } = setup();
    expect(() => service.open("acme.x", { view: "acme.x.tab", resource: { uri: "file:///d", access: "read" } })).toThrow(/only from a command/);
    const live = invocations.begin("acme.other", ["file:///d"]);
    expect(() => service.open("acme.x", { view: "acme.x.tab", resource: { uri: "file:///d", access: "read" } })).toThrow();
    void live.end();
    expect(kernel.call).not.toHaveBeenCalled();
  });

  it("grant the tab while the invocation is open, and release the grant when the tab closes", async () => {
    const { service, invocations, kernel, model } = setup();
    const live = invocations.begin("acme.x", ["file:///d"]);
    const tabId = service.open("acme.x", { view: "acme.x.tab", resource: { uri: "file:///d", access: "write" } })!;
    expect(resourceOf(model, tabId)).toEqual({ uri: "file:///d", access: "write", granted: false });
    await live.end();
    // The invocation stayed open until the grant landed.
    expect(kernel.call).toHaveBeenCalledWith("broker.openResource", { plugin: "acme.x", uri: "file:///d", access: "write" });
    expect(resourceOf(model, tabId)).toEqual({ uri: "file:///d", access: "write", granted: true });
    expect(service.grantOf(tabId)).toBe("r1");
    (model as unknown as { closeTab(id: string): void }).closeTab(tabId);
    expect(kernel.call).toHaveBeenCalledWith("broker.closeResource", { grantId: "r1" });
    expect(service.grantOf(tabId)).toBeUndefined();
  });

  it("do not ask again for a tab that already holds enough access", async () => {
    const { service, invocations, kernel } = setup();
    let live = invocations.begin("acme.x", ["file:///d"]);
    const first = service.open("acme.x", { view: "acme.x.tab", resource: { uri: "file:///d", access: "write" } });
    await live.end();
    live = invocations.begin("acme.x", ["file:///d"]);
    expect(service.open("acme.x", { view: "acme.x.tab", resource: { uri: "file:///d", access: "read" } })).toBe(first);
    await live.end();
    expect(vi.mocked(kernel.call).mock.calls.filter(([m]) => m === "broker.openResource")).toHaveLength(1);
  });

  it("keep the tab ungranted when the broker refuses", async () => {
    const { service, invocations, kernel, model } = setup();
    vi.mocked(kernel.call).mockRejectedValueOnce({ code: "forbidden", message: "no" });
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const live = invocations.begin("acme.x", ["file:///d"]);
    const tabId = service.open("acme.x", { view: "acme.x.tab", resource: { uri: "file:///d", access: "read" } })!;
    await live.end();
    expect(resourceOf(model, tabId)?.granted).toBe(false);
    warn.mockRestore();
  });
});
