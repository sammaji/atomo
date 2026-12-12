// Renders the tab into a Remote DOM root, as the sandbox does, against a fake
// `ctx`: scanning, chart ↔ table sync, the chart toggle and Move to Trash.

// First: the remote face installs the worker DOM polyfill everything below needs.
import "@atomo/ui/remote";
import { PluginContextProvider, type DiskUsageResult, type PluginContext, type TabViewData } from "@atomo/sdk";
import { RemoteRootElement } from "@remote-dom/core/elements";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it, vi } from "vitest";
import { sampleTree } from "./fixtures";
import { DEFAULT_CONFIG } from "./settings";
import { UsageTab } from "./UsageTab";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
if (!customElements.get("remote-root")) customElements.define("remote-root", RemoteRootElement);

const H = "file:///home";

interface RemoteNode {
  localName?: string;
  childNodes?: ArrayLike<RemoteNode>;
  textContent?: string | null;
  [prop: string]: unknown;
}

function all(node: RemoteNode, tag: string, out: RemoteNode[] = []): RemoteNode[] {
  for (const child of Array.from(node.childNodes ?? [])) {
    if (child.localName === tag) out.push(child);
    all(child, tag, out);
  }
  return out;
}

const one = (node: RemoteNode, tag: string) => all(node, tag)[0]!;
const text = (node: RemoteNode) => node.textContent ?? "";
const fire = async (el: RemoteNode, event: string, detail?: unknown) =>
  act(async () => {
    (el as unknown as EventTarget).dispatchEvent(new CustomEvent(event, { detail }));
  });
const button = (root: RemoteNode, label: string) => all(root, "atomo-button").find((b) => text(b).includes(label));

function fakeContext(result: DiskUsageResult) {
  const ctx = {
    vfs: {
      diskUsage: vi.fn(async (_uri: string, options: { onProgress?(p: { scanned: number; bytes: number }): void }) => {
        options.onProgress?.({ scanned: 10, bytes: 100 });
        return result;
      }),
    },
    workbench: { updateTab: vi.fn(), reveal: vi.fn(async () => {}), navigate: vi.fn(async () => {}) },
    ui: { confirm: vi.fn(async () => true), notify: vi.fn() },
    commands: { execute: vi.fn(async () => ({ jobId: "j1" })) },
  };
  return ctx;
}

async function renderTab(tab: TabViewData, cleanup = false) {
  const result: DiskUsageResult = { root: sampleTree(), scanned: 70, bytes: 2755, errors: 2, elapsedMs: 1234 };
  const ctx = fakeContext(result);
  const el = document.createElement("remote-root") as unknown as RemoteNode;
  const root = createRoot(el as unknown as Element);
  const render = async (t: TabViewData) =>
    act(async () =>
      root.render(
        <PluginContextProvider ctx={ctx as unknown as PluginContext}>
          <UsageTab tab={t} config={DEFAULT_CONFIG} cleanup={cleanup} />
        </PluginContextProvider>,
      ),
    );
  await render(tab);
  return { el, ctx, render, unmount: () => act(() => root.unmount()) };
}

const tab = (state: unknown = null, granted = true): TabViewData => ({ tabId: "t1", state, active: true, resource: { uri: H, access: "read", granted } });

describe("UsageTab", () => {
  it("asks for access instead of scanning when the grant is gone", async () => {
    const { el, ctx, unmount } = await renderTab(tab(null, false));
    expect(ctx.vfs.diskUsage).not.toHaveBeenCalled();
    expect(one(el, "atomo-empty-state")["title"]).toBe("No access");
    await unmount();
  });

  it("scans with the configured depth and shows the chart, contents and insights", async () => {
    const { el, ctx, unmount } = await renderTab(tab());
    expect(ctx.vfs.diskUsage).toHaveBeenCalledWith(H, expect.objectContaining({ maxDepth: 6, minFraction: 0.002 }));
    const chart = one(el, "atomo-sunburst");
    expect((chart["root"] as { value: number }).value).toBe(2755);
    expect(chart["focusId"]).toBe(H);
    expect(text(el)).toContain("2.8 KB in 66 items");
    expect(all(el, "atomo-banner").map((b) => b["title"])).toContain("2 items could not be read");
    const [contents] = all(el, "atomo-data-table");
    const rows = contents!["rows"] as Array<{ id: string; cells: Record<string, string> }>;
    expect(rows.map((r) => r.cells.name)).toEqual(["projects", "media", "archive.zip", "deep", "notes.md"]);
    expect(rows[0]!.cells).toMatchObject({ size: "1.1 KB", share: "38 %", items: "6" });
    // The insights tab is rendered too: the cache folders add up to 1 KB.
    expect(all(el, "atomo-badge").map(text)).toContain("1.0 KB");
    await unmount();
  });

  it("keeps chart, breadcrumb and table in sync", async () => {
    const { el, unmount } = await renderTab(tab());
    await fire(one(el, "atomo-sunburst"), "select", `${H}/projects/app/src`);
    expect(one(el, "atomo-sunburst")["selectedId"]).toBe(`${H}/projects/app/src`);
    expect(all(el, "atomo-data-table")[0]!["selectedKeys"]).toEqual([`${H}/projects`]);
    expect(all(el, "atomo-card").some((c) => c["title"] === "src")).toBe(true);

    await fire(one(el, "atomo-sunburst"), "focuschange", `${H}/projects`);
    expect(one(el, "atomo-sunburst")["focusId"]).toBe(`${H}/projects`);
    expect(all(el, "atomo-link").map(text)).toEqual(["home"]);
    expect(all(el, "atomo-data-table")[0]!["selectedKeys"]).toEqual([`${H}/projects/app`]);

    await fire(all(el, "atomo-data-table")[0]!, "rowaction", `${H}/projects/lib`);
    expect(one(el, "atomo-sunburst")["focusId"]).toBe(`${H}/projects/lib`);
    expect(all(el, "atomo-link").map(text)).toEqual(["home", "projects"]);

    await fire(all(el, "atomo-link")[0]!, "press");
    expect(one(el, "atomo-sunburst")["focusId"]).toBe(H);
    await unmount();
  });

  it("switches charts through the tab state", async () => {
    const { el, ctx, render, unmount } = await renderTab(tab());
    await fire(button(el, "Treemap")!, "press");
    expect(ctx.workbench.updateTab).toHaveBeenCalledWith("t1", { state: { chart: "treemap" } });
    await render(tab({ chart: "treemap" }));
    expect(all(el, "atomo-sunburst")).toHaveLength(0);
    expect(all(el, "atomo-treemap")).toHaveLength(1);
    await unmount();
  });

  it("offers Move to Trash only with write access, and drops the item afterwards", async () => {
    const read = await renderTab(tab());
    await fire(one(read.el, "atomo-sunburst"), "select", `${H}/archive.zip`);
    expect(button(read.el, "Reveal in Atomo")).toBeTruthy();
    expect(button(read.el, "Move to Trash")).toBeUndefined();
    await fire(button(read.el, "Reveal in Atomo")!, "press");
    expect(read.ctx.workbench.reveal).toHaveBeenCalledWith(`${H}/archive.zip`);
    await read.unmount();

    const write = await renderTab({ ...tab(), resource: { uri: H, access: "write", granted: true } }, true);
    await fire(one(write.el, "atomo-sunburst"), "select", `${H}/archive.zip`);
    await fire(button(write.el, "Move to Trash")!, "press");
    await act(async () => {});
    expect(write.ctx.ui.confirm).toHaveBeenCalled();
    expect(write.ctx.commands.execute).toHaveBeenCalledWith("atomo.ops.trash", undefined, { resources: [`${H}/archive.zip`], reportErrors: false });
    expect((one(write.el, "atomo-sunburst")["root"] as { value: number }).value).toBe(2555);
    expect(one(write.el, "atomo-sunburst")["selectedId"]).toBeNull();
    await write.unmount();
  });
});
