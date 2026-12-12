import { describe, expect, it, vi } from "vitest";
import { AtomoError } from "@atomo/sdk";
import { command, plugin, registry, whenEngine } from "../test/fixtures";
import { CommandService, missingRequired } from "./commands";
import { ContextKeyService } from "./context";
import type { KernelPort } from "./kernelPort";

async function setup(opts: { prompt?: Record<string, unknown> | undefined } = {}) {
  const reg = registry({
    plugins: [plugin("t.front"), plugin("t.back", { frontend: null, hasBackend: true })],
    commands: [
      command("t.front.go", { plugin: "t.front" }),
      command("t.front.goTo", { plugin: "t.front", args: { type: "object", required: ["location"], properties: { location: { type: "string" } } } }),
      command("t.front.needsSel", { plugin: "t.front", enablement: "selection.count > 0" }),
      command("t.back.trash", { plugin: "t.back", half: "backend" }),
    ],
  });
  const ctx = new ContextKeyService(await whenEngine());
  const kernel: KernelPort = { call: vi.fn(async () => "kernel-result") as KernelPort["call"], stream: vi.fn() as KernelPort["stream"] };
  const activateFor = vi.fn(async () => {});
  const promptArgs = vi.fn(async () => opts.prompt);
  const selection = vi.fn(async () => ["file:///a", "file:///b"]);
  const svc = new CommandService({ registry: reg, context: ctx, kernel, activateFor, selection, promptArgs, window: "main" });
  return { svc, ctx, kernel, activateFor, promptArgs, selection };
}

describe("command routing", () => {
  it("routes frontend commands to their handler, activating the plugin first", async () => {
    const { svc, activateFor } = await setup();
    const handler = vi.fn(() => 42);
    activateFor.mockImplementation(async () => {
      svc.register("t.front", "t.front.go", handler, { resources: "none" });
    });
    await expect(svc.execute("t.front.go", { x: 1 }, { source: "keybinding" })).resolves.toBe(42);
    expect(activateFor).toHaveBeenCalledWith("t.front.go", "t.front");
    expect(handler).toHaveBeenCalledWith({ x: 1 }, { source: "keybinding", trustedGesture: true, caller: "user", window: "main", resources: [] });
  });

  it("fills resources from the selection for gestures, never for plugin calls", async () => {
    const { svc, selection } = await setup();
    const handler = vi.fn();
    svc.register("t.front", "t.front.go", handler);
    await svc.execute("t.front.go", undefined, { source: "menu" });
    expect(handler.mock.calls[0]![1]).toMatchObject({ trustedGesture: true, resources: ["file:///a", "file:///b"] });
    await svc.execute("t.front.go", undefined, { source: "plugin", callerPlugin: "t.other" });
    expect(handler.mock.calls[1]![1]).toEqual({ source: "plugin", trustedGesture: false, caller: "t.other", window: "main", resources: [] });
    expect(selection).toHaveBeenCalledTimes(1);
  });

  it("sends backend commands to the kernel with source, resources and caller", async () => {
    const { svc, kernel } = await setup();
    await expect(svc.execute("t.back.trash", { permanent: false }, { source: "keybinding" })).resolves.toBe("kernel-result");
    expect(kernel.call).toHaveBeenCalledWith("commands.execute", {
      id: "t.back.trash",
      args: { permanent: false },
      source: "keybinding",
      resources: ["file:///a", "file:///b"],
      window: "main",
      callerPlugin: null,
    });
    await svc.execute("t.back.trash", undefined, { source: "plugin", callerPlugin: "t.front", resources: ["file:///x"] });
    expect(kernel.call).toHaveBeenLastCalledWith("commands.execute", expect.objectContaining({ callerPlugin: "t.front", resources: ["file:///x"], args: null }));
  });

  it("prompts for missing required args on user invocations, and cancels cleanly", async () => {
    const { svc, promptArgs } = await setup({ prompt: { location: "/tmp" } });
    const handler = vi.fn();
    svc.register("t.front", "t.front.goTo", handler);
    await svc.execute("t.front.goTo", undefined, { source: "palette" });
    expect(promptArgs).toHaveBeenCalledTimes(1);
    expect(handler.mock.calls[0]![0]).toEqual({ location: "/tmp" });
    await svc.execute("t.front.goTo", { location: "/x" }, { source: "palette" });
    expect(promptArgs).toHaveBeenCalledTimes(1); // complete args: no prompt
    expect(missingRequired({ required: ["a", "b"] }, { a: 1, b: "" })).toEqual(["b"]);

    const cancelled = await setup({ prompt: undefined });
    const h2 = vi.fn();
    cancelled.svc.register("t.front", "t.front.goTo", h2);
    await expect(cancelled.svc.execute("t.front.goTo", {}, { source: "palette" })).resolves.toBeUndefined();
    expect(h2).not.toHaveBeenCalled();
  });

  it("refuses disabled commands, foreign registrations and private commands of others", async () => {
    const { svc, ctx } = await setup();
    svc.register("t.front", "t.front.needsSel", () => "ok");
    await expect(svc.execute("t.front.needsSel", undefined, { source: "menu" })).rejects.toMatchObject({ code: "disabled" });
    ctx.set("selection.count", 1);
    await expect(svc.execute("t.front.needsSel", undefined, { source: "menu" })).resolves.toBe("ok");
    expect(() => svc.register("t.back", "t.front.go", () => {})).toThrow(AtomoError);
    expect(() => svc.register("t.back", "t.back.trash", () => {})).toThrow(/handler "frontend"/);
    svc.register("t.front", "t.front.private", () => "secret");
    await expect(svc.execute("t.front.private", undefined, { source: "plugin", callerPlugin: "t.front" })).resolves.toBe("secret");
    await expect(svc.execute("t.front.private", undefined, { source: "plugin", callerPlugin: "t.back" })).rejects.toMatchObject({ code: "not_found" });
    await expect(svc.execute("nope.cmd", undefined, { source: "palette" })).rejects.toMatchObject({ code: "not_found" });
  });

  it("disposing a registration unbinds it", async () => {
    const { svc } = await setup();
    const d = svc.register("t.front", "t.front.go", () => 1);
    expect(svc.hasHandler("t.front.go")).toBe(true);
    d.dispose();
    expect(svc.hasHandler("t.front.go")).toBe(false);
  });
});
