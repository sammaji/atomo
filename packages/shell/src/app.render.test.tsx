// @vitest-environment happy-dom
// Boots the shell the way main.tsx does, with every first-party frontend plugin
// over a fake kernel, renders the real App and checks the window isn't empty.
// Guards against render loops and crashes that leave a blank window.

import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { whenEngine } from "./test/fixtures";
import { MemoryListing, registryFromManifests } from "./test/harness";
import type { PluginInfo, RegistrySnapshot } from "@atomo/sdk";
import type { KernelPort } from "./core/kernelPort";
import { Shell } from "./shell";
import { App } from "./App";
import { RootErrorBoundary } from "./fatal";
import { discoverFrontendModules } from "./host/modules";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

interface BootOptions {
  /** Change the registry built from the manifests (extra plugins, contributions). */
  registry?(snapshot: RegistrySnapshot): void;
  /** Plugin storage to start with: `<plugin>||<key>` → value. */
  storage?: Record<string, unknown>;
  /** Answers for extra kernel methods. */
  answers?: Record<string, unknown>;
}

function fakeKernel(options: BootOptions = {}): KernelPort & { storage: Map<string, unknown> } {
  const storage = new Map<string, unknown>(Object.entries(options.storage ?? {}));
  return {
    storage,
    call: vi.fn(async (method: string, params?: unknown) => {
      const p = (params ?? {}) as Record<string, unknown>;
      if (options.answers && method in options.answers) return options.answers[method];
      if (method === "storage.get") return storage.get(`${p.plugin}|${p.scope}|${p.key}`) ?? null;
      if (method === "storage.set") return void storage.set(`${p.plugin}|${p.scope}|${p.key}`, p.value);
      if (method === "settings.getAll") return {};
      if (method === "vfs.providers") return [];
      if (method === "vfs.segments") return [];
      if (method === "types.detect") return [];
      if (method === "os.platform") return { os: "macos", arch: "aarch64", homeUri: "file:///Users/me/", volumes: [] };
      if (method === "jobs.list" || method === "ops.activity" || method === "ops.interrupted" || method === "broker.pending") return [];
      if (method === "ops.undoStack") return { undo: [], redo: [] };
      throw { code: "not_found", message: `no such method: ${method}` };
    }) as KernelPort["call"],
    stream: vi.fn(async () => ({ subscriptionId: 1 })) as KernelPort["stream"],
  };
}

async function bootLikeMain(container: HTMLElement, options: BootOptions = {}) {
  const { snapshot, settings } = registryFromManifests();
  options.registry?.(snapshot);
  const kernel = fakeKernel(options);
  const shell = new Shell({
    hello: { secret: "s", platform: "macos", homeUri: "file:///Users/me/", uptimeMs: 0 },
    bootstrap: { registry: snapshot, settings, context: { "platform.os": "macos" } },
    kernel,
    engine: await whenEngine(),
    loaders: discoverFrontendModules(),
    createListing: () => new MemoryListing(),
  });
  shell.start();
  await shell.host.activateByEvent("onStartup");
  const shown = new Set(shell.workbench.getState().tabs.flatMap((t) => (t.kind === "location" ? [t.viewMode] : [])));
  await Promise.allSettled(
    shell.registry
      .items<{ id: string }>("atomo.workbench/locationViews")
      .filter((v) => shown.has(v.value.id))
      .map((v) => shell.host.activate(v.plugin, `onLocationView:${v.value.id}`)),
  );
  const root = createRoot(container);
  await act(async () => {
    root.render(
      <RootErrorBoundary>
        <App shell={shell} />
      </RootErrorBoundary>,
    );
  });
  await act(async () => {
    await shell.host.activateByEvent("onStartupFinished");
    await new Promise((r) => setTimeout(r, 50));
  });
  return { shell, root, kernel };
}

describe("the app window", () => {
  let unmount: (() => void) | null = null;
  afterEach(() => {
    unmount?.();
    unmount = null;
  });

  it("renders the default layout with every first-party plugin, without errors", async () => {
    const errors: unknown[] = [];
    const spy = vi.spyOn(console, "error").mockImplementation((...args) => void errors.push(args));
    const container = document.createElement("div");
    document.body.append(container);
    const { root } = await bootLikeMain(container);
    unmount = () => act(() => root.unmount());
    spy.mockRestore();

    expect(container.querySelector('[role="alert"]')?.textContent ?? null).toBeNull();
    const reactErrors = errors.filter((e) => /Maximum update depth|Minified React error|getSnapshot should be cached/.test(String(e)));
    expect(reactErrors).toEqual([]);
    // The layout drew its chrome and the location view.
    expect(container.textContent?.length ?? 0).toBeGreaterThan(0);
    expect(container.querySelectorAll("button").length).toBeGreaterThan(3);
  }, 30_000);

  it("starts with the bottom panel collapsed, even when the last session had it open", async () => {
    const container = document.createElement("div");
    document.body.append(container);
    const session = { version: 2, tabs: [{ kind: "location", uri: "file:///Users/me/" }], activeTab: 0, parts: { sidebar: true, inspector: false, panel: true } };
    const { shell, root } = await bootLikeMain(container, { storage: { "atomo.workbench||session": session } });
    unmount = () => act(() => root.unmount());
    expect(shell.workbench.getState().parts.panel).toBe(false);
  }, 30_000);

  it("lists extension rows and plugins waiting for approval in the sidebar", async () => {
    const container = document.createElement("div");
    document.body.append(container);
    const info = (id: string, extra: Partial<PluginInfo> = {}): PluginInfo => ({
      id,
      version: "0.1.0",
      displayName: id,
      description: "",
      tier: "dev",
      state: "resolved",
      error: null,
      warnings: [],
      hasBackend: false,
      frontend: "sandbox",
      dependencies: [],
      activationEvents: [],
      ...extra,
    });
    const summary = { plugin: "acme.git", displayName: "Acme Git", version: "0.1.0", tier: "dev", lines: [{ text: "Run git", kind: "required", right: "exec", risk: "high" }], needsNoPermissions: false, needsConsent: true, added: [], dependencies: [], addedDependencies: [] };
    const { shell, root, kernel } = await bootLikeMain(container, {
      answers: { "broker.pending": { prompts: [], consents: [summary] } },
      registry(snapshot) {
        snapshot.plugins.push(info("acme.disk", { displayName: "Acme Disk" }), info("acme.git", { displayName: "Acme Git", state: "disabled", needsConsent: true }));
        snapshot.commands.push({ id: "acme.disk.analyze", title: "Analyze", plugin: "acme.disk", half: "frontend", hidden: false, access: ["location:read"] } as RegistrySnapshot["commands"][number]);
        (snapshot.contributions["atomo.workbench/sidebarItems"] ??= []).push({
          plugin: "acme.disk",
          value: [
            {
              id: "acme.disk.root",
              title: "Disk Analyzer",
              icon: "chart-pie",
              children: [
                { id: "acme.disk.here", title: "This Folder", command: "acme.disk.analyze", resource: "location" },
                { id: "acme.disk.home", title: "Home Folder", command: "acme.disk.analyze", resource: "home" },
                { id: "acme.disk.never", title: "Hidden", command: "acme.disk.analyze", when: "false" },
              ],
            },
          ],
        });
      },
    });
    unmount = () => act(() => root.unmount());
    const calls: Array<{ source: string; trustedGesture: boolean; resources: string[] }> = [];
    shell.commands.register("acme.disk", "acme.disk.analyze", (_args, inv) => void calls.push({ source: inv.source, trustedGesture: inv.trustedGesture, resources: inv.resources }));

    const sidebar = container.querySelector('[aria-label="Sidebar"]')!;
    expect(sidebar.textContent).toContain("Extensions");
    expect(sidebar.querySelector('[data-pending-plugin="acme.git"]')?.textContent).toContain("Needs approval");
    expect(container.querySelector('[role="status"] [data-pending-approvals="1"]')?.textContent).toBe("1 plugin needs approval");

    // Collapsed at first; expanding shows the children (minus those whose when-clause is false) and is remembered.
    expect(sidebar.textContent).not.toContain("Home Folder");
    await act(async () => (sidebar.querySelector('[aria-label="Expand Disk Analyzer"]') as HTMLButtonElement).click());
    expect(sidebar.textContent).toContain("Home Folder");
    expect(sidebar.textContent).not.toContain("Hidden");
    expect(kernel.storage.get("atomo.places||extensions.expanded")).toEqual(["acme.disk/acme.disk.root"]);

    // A row runs its command as a pointer gesture on the resource it names.
    await act(async () => (sidebar.querySelector('[data-sidebar-item="acme.disk/acme.disk.root/acme.disk.home"]') as HTMLButtonElement).click());
    await act(async () => void (await new Promise((r) => setTimeout(r, 10))));
    expect(calls).toEqual([{ source: "pointer", trustedGesture: true, resources: ["file:///Users/me/"] }]);
    await act(async () => (sidebar.querySelector('[data-sidebar-item="acme.disk/acme.disk.root/acme.disk.here"]') as HTMLButtonElement).click());
    await act(async () => void (await new Promise((r) => setTimeout(r, 10))));
    const here = shell.workbench.getState().tabs.find((t) => t.id === shell.workbench.getState().activeTabId);
    expect(calls[1]).toEqual({ source: "pointer", trustedGesture: true, resources: [here?.kind === "location" ? here.uri : "?"] });

    // The waiting plugin's row opens its consent dialog, with no grant button focused or live yet.
    await act(async () => (sidebar.querySelector('[data-pending-plugin="acme.git"]') as HTMLButtonElement).click());
    await act(async () => void (await new Promise((r) => setTimeout(r, 50))));
    const dialog = document.querySelector('[role="dialog"]');
    expect(dialog?.textContent).toContain("Allow Acme Git?");
    const allow = [...dialog!.querySelectorAll("button")].find((b) => b.textContent === "Allow")!;
    expect(allow.disabled).toBe(true);
    expect(document.activeElement).not.toBe(allow);
  }, 30_000);
});
