import { describe, expect, it, vi } from "vitest";
import { command, plugin, registry, whenEngine } from "../test/fixtures";
import { CommandService } from "./commands";
import { ContextKeyService } from "./context";
import { InvocationTracker } from "./invocations";
import type { KernelPort } from "./kernelPort";

async function setup(selected: string[]) {
  const reg = registry({
    plugins: [plugin("t.front"), plugin("t.back", { frontend: null, hasBackend: true })],
    commands: [
      command("t.front.here", { plugin: "t.front", access: ["location:read"] }),
      command("t.front.both", { plugin: "t.front", access: ["location:read", "selection:read"] }),
      command("t.front.sel", { plugin: "t.front", access: ["selection:read"] }),
      command("t.back.scan", { plugin: "t.back", half: "backend", access: ["location:read"] }),
    ],
  });
  const kernel: KernelPort = { call: vi.fn(async () => null) as KernelPort["call"], stream: vi.fn() as KernelPort["stream"] };
  const invocations = new InvocationTracker();
  const svc = new CommandService({
    registry: reg,
    context: new ContextKeyService(await whenEngine()),
    kernel,
    activateFor: async () => {},
    selection: async () => selected,
    location: () => "file:///here",
    invocations,
    promptArgs: async () => undefined,
    window: "main",
  });
  return { svc, kernel, invocations };
}

describe("location intents", () => {
  it("hand location commands the folder the user is in", async () => {
    const { svc, kernel } = await setup(["file:///here/a"]);
    const seen: string[][] = [];
    for (const id of ["t.front.here", "t.front.both", "t.front.sel"]) svc.register("t.front", id, (_a, inv) => void seen.push(inv.resources));
    await svc.execute("t.front.here", undefined, { source: "menu" });
    await svc.execute("t.front.both", undefined, { source: "menu" });
    await svc.execute("t.front.sel", undefined, { source: "menu" });
    await svc.execute("t.back.scan", undefined, { source: "toolbar" });
    expect(seen).toEqual([["file:///here"], ["file:///here/a"], ["file:///here/a"]]);
    expect(vi.mocked(kernel.call).mock.calls[0]![1]).toMatchObject({ id: "t.back.scan", resources: ["file:///here"] });
  });

  it("falls back to the location when nothing is selected, and never for plugin calls", async () => {
    const { svc } = await setup([]);
    const seen: string[][] = [];
    svc.register("t.front", "t.front.both", (_a, inv) => void seen.push(inv.resources));
    await svc.execute("t.front.both", undefined, { source: "keybinding" });
    await svc.execute("t.front.both", undefined, { source: "plugin", callerPlugin: "t.other" });
    expect(seen).toEqual([["file:///here"], []]);
  });
});

describe("live invocations", () => {
  it("are tracked while a gesture-run handler runs, and end after the work they hold", async () => {
    const { svc, invocations } = await setup([]);
    let release!: () => void;
    const held = new Promise<void>((r) => (release = r));
    let during: boolean | undefined;
    svc.register("t.front", "t.front.here", () => {
      const live = invocations.find("t.front", "file:///here");
      during = !!live;
      live?.hold(held);
    });
    let done = false;
    const run = svc.execute("t.front.here", undefined, { source: "menu" }).then(() => (done = true));
    await new Promise((r) => setTimeout(r, 5));
    expect(during).toBe(true);
    expect(done).toBe(false);
    expect(invocations.find("t.front", "file:///here")).toBeDefined();
    release();
    await run;
    expect(invocations.find("t.front", "file:///here")).toBeUndefined();
    // Plugin-initiated calls are not user invocations.
    await svc.execute("t.front.here", undefined, { source: "plugin", callerPlugin: "t.front", resources: ["file:///here"] });
    expect(during).toBe(false);
  });
});
