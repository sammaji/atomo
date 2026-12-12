// Integration: the real shell services + the real atomo.workbench frontend,
// over a fake kernel and an in-memory listing, with a registry built from the
// repo's manifests the way the kernel builds it.

import { describe, expect, it, vi } from "vitest";
import { whenEngine } from "./test/fixtures";
import { MemoryListing, registryFromManifests } from "./test/harness";
import type { KernelPort } from "./core/kernelPort";
import { Shell } from "./shell";
import type { ModuleLoader } from "./host/pluginHost";

async function boot() {
  const { snapshot, settings } = registryFromManifests();
  const storage = new Map<string, unknown>();
  const kernel: KernelPort = {
    call: vi.fn(async (method: string, params?: unknown) => {
      const p = (params ?? {}) as Record<string, unknown>;
      if (method === "storage.get") return storage.get(`${p.plugin}|${p.scope}|${p.key}`) ?? null;
      if (method === "storage.set") return void storage.set(`${p.plugin}|${p.scope}|${p.key}`, p.value);
      if (method === "commands.execute") return { ran: p.id };
      if (method === "types.detect" || method === "vfs.providers") throw { code: "not_found", message: `no such method: ${method}` };
      return null;
    }) as KernelPort["call"],
    stream: vi.fn(async () => ({ subscriptionId: 1 })) as KernelPort["stream"],
  };
  const loaders = new Map<string, ModuleLoader>([["atomo.workbench", () => import("../../../plugins/workbench/frontend/index")]]);
  const shell = new Shell({
    hello: { secret: "s", platform: "macos", homeUri: "file:///Users/me/", uptimeMs: 0 },
    bootstrap: { registry: snapshot, settings, context: { "platform.os": "macos" } },
    kernel,
    engine: await whenEngine(),
    loaders,
    createListing: () => new MemoryListing(),
  });
  shell.start();
  await shell.host.activate("atomo.workbench", "onStartup");
  return { shell, kernel, storage };
}

describe("shell + atomo.workbench", () => {
  it("boots the workbench model at home and exposes pane context keys", async () => {
    const { shell } = await boot();
    const pane = shell.workbench.activePane()!;
    expect(pane.tab().uri).toBe("file:///Users/me/");
    expect(pane.listing.getState().total).toBe(30);
    expect(shell.context.get("pane.location.scheme")).toBe("file");
    expect(shell.context.get("pane.canGoBack")).toBe(false);
    expect(shell.context.get("pane.viewMode")).toBe("list");
    expect(shell.keybindings.label("atomo.workbench.goUp")).toBe("⌘↑");
  });

  it("navigates with history through commands and keybinding sources", async () => {
    const { shell } = await boot();
    await shell.commands.execute("atomo.workbench.navigate", { uri: "file:///Users/me/Documents/" }, { source: "palette" });
    expect(shell.context.get("pane.canGoBack")).toBe(true);
    await shell.commands.execute("atomo.workbench.goBack", undefined, { source: "keybinding" });
    const tab = shell.workbench.activePane()!.tab();
    expect(tab.uri).toBe("file:///Users/me/");
    expect(tab.forward).toEqual(["file:///Users/me/Documents/"]);
    await expect(shell.commands.execute("atomo.workbench.goBack", undefined, { source: "keybinding" })).rejects.toMatchObject({ code: "disabled" });
  });

  it("keeps the selection on the same entries across a re-sort and resolves it to URIs", async () => {
    const { shell } = await boot();
    const pane = shell.workbench.activePane()!;
    const row = pane.listing.getRow(4)!.row; // f4 (sorted by name, numeric)
    pane.select({ type: "click", index: 4, row });
    pane.select({ type: "click", index: 6, row: pane.listing.getRow(6)!.row, range: true });
    await vi.waitFor(() => expect(shell.context.get("selection.count")).toBe(3));
    const before = await shell.workbench.resolveSelection();
    await shell.commands.execute("atomo.workbench.sortBy", { key: "size" }, { source: "menu" });
    await vi.waitFor(() => expect(pane.listing.getState().spec.sort).toBe("size"));
    expect(await shell.workbench.resolveSelection()).toEqual(before);
    expect(before).toEqual(["file:///Users/me/f4", "file:///Users/me/f5", "file:///Users/me/f6/"]);
    expect(shell.context.get("selection.kinds")).toEqual(["directory", "file"]);
  });

  it("routes backend commands with the selection as resources and computes context menus", async () => {
    const { shell, kernel } = await boot();
    const pane = shell.workbench.activePane()!;
    pane.select({ type: "click", index: 1, row: pane.listing.getRow(1)!.row });
    // A menu item to a backend command contributed by another plugin works the same way.
    const items = shell.menus.build("resource/context");
    expect(items.find((i) => i.kind === "command" && i.command === "atomo.workbench.open")).toBeTruthy();
    expect(items.find((i) => i.kind === "command" && i.command === "atomo.places.addToFavorites")).toBeUndefined(); // f1 is a file
    await expect(shell.commands.execute("atomo.os.open", {}, { source: "pointer" })).rejects.toMatchObject({ code: "not_found" });
    expect((kernel.call as ReturnType<typeof vi.fn>).mock.calls.some((c) => c[0] === "commands.execute")).toBe(false);
  });

  it("persists per-location view settings and restores them on navigation", async () => {
    const { shell, storage } = await boot();
    await shell.commands.execute("atomo.workbench.sortBy", { key: "size", direction: "desc" }, { source: "menu" });
    expect(storage.get("atomo.workbench|location:file:///Users/me/|view")).toMatchObject({ sort: "size", direction: "desc" });
    await shell.workbench.navigate("file:///tmp/");
    expect(shell.workbench.activePane()!.tab().spec.sort).toBe("name");
    await shell.commands.execute("atomo.workbench.goBack", undefined, { source: "toolbar" });
    expect(shell.workbench.activePane()!.tab().spec).toMatchObject({ sort: "size", direction: "desc" });
  });

  it("opens, reuses and closes plugin tabs next to location tabs", async () => {
    const { shell } = await boot();
    const settingsTab = shell.workbench.openTab({ view: "atomo.settings-ui.settings" })!;
    expect(shell.context.get("tab.kind")).toBe("view");
    expect(shell.context.get("tabs.count")).toBe(2);
    expect(shell.workbench.activePane()).toBeNull();
    await expect(shell.commands.execute("atomo.workbench.goUp", undefined, { source: "keybinding" })).rejects.toMatchObject({ code: "disabled" });
    // Opening the same tab type again brings the existing tab forward.
    await shell.commands.execute("atomo.workbench.openTab", { view: "atomo.settings-ui.settings" }, { source: "palette" });
    expect(shell.workbench.getState().tabs).toHaveLength(2);
    expect(shell.workbench.getState().activeTabId).toBe(settingsTab);
    expect(() => shell.workbench.openTab({ view: "acme.unknown" })).toThrow(/no tab type/);
    // Navigating from a plugin tab goes back to the location tab.
    await shell.workbench.navigate("file:///tmp/");
    expect(shell.context.get("tab.kind")).toBe("location");
    expect(shell.workbench.activePane()!.tab().uri).toBe("file:///tmp/");
    shell.workbench.closeTab(settingsTab);
    expect(shell.workbench.getState().tabs).toHaveLength(1);
    await shell.commands.execute("atomo.workbench.reopenClosedTab", undefined, { source: "keybinding" });
    expect(shell.workbench.getState().tabs.map((t) => t.kind)).toEqual(["location", "view"]);
  });

  it("keeps only one row of tabs: new, cycle, close", async () => {
    const { shell } = await boot();
    await shell.commands.execute("atomo.workbench.newTab", undefined, { source: "keybinding" });
    expect(shell.context.get("tabs.count")).toBe(2);
    await shell.commands.execute("atomo.workbench.nextTab", undefined, { source: "keybinding" });
    await shell.commands.execute("atomo.workbench.closeTab", undefined, { source: "keybinding" });
    expect(shell.workbench.getState().tabs).toHaveLength(1);
    await expect(shell.commands.execute("atomo.workbench.splitPane", undefined, { source: "keybinding" })).rejects.toMatchObject({ code: "not_found" });
  });

  it("lets only the declaring plugin update a plugin tab", async () => {
    const { shell } = await boot();
    const tabId = shell.workbench.openTab({ view: "atomo.settings-ui.settings", state: { page: "general" } })!;
    const info = shell.registry.plugin("atomo.places")!;
    const ctx = shell.createContext({ ...info, tier: "community", frontend: "sandbox" }, (d) => d);
    expect(() => ctx.workbench.updateTab(tabId, { title: "x" })).toThrow(/cannot update/);
    shell.workbench.updateTab(tabId, { state: { page: "atomo.view-grid" } });
    expect(shell.workbench.getState().tabs.find((t) => t.id === tabId)).toMatchObject({ state: { page: "atomo.view-grid" } });
  });
});
