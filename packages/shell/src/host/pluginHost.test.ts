import { describe, expect, it, vi } from "vitest";
import { definePlugin, type Disposable, type PluginContext } from "@atomo/sdk";
import { plugin, registry } from "../test/fixtures";
import { PluginHost, type ModuleLoader } from "./pluginHost";

function harness(loaders: Record<string, ModuleLoader>, plugins = Object.keys(loaders).map((id) => plugin(id))) {
  const reg = registry({ plugins });
  const reports: Array<[string, string, string | null]> = [];
  const disposed: string[] = [];
  const host = new PluginHost({
    registry: reg,
    loaders: new Map(Object.entries(loaders)),
    timeoutMs: 100,
    report: (id, state, error) => reports.push([id, state, error]),
    createContext: (info, track) =>
      ({
        plugin: { id: info.id },
        track,
        // A registration API that tracks into the ledger like the real one.
        commands: { register: (id: string) => track({ dispose: () => disposed.push(id) } as Disposable) },
      }) as unknown as PluginContext,
  });
  return { host, reports, disposed, reg };
}

describe("frontend plugin host", () => {
  it("loads lazily, activates once, and reports states", async () => {
    const load = vi.fn(async () => ({ default: definePlugin({ activate: (ctx) => void ctx.commands.register("t.a.x", () => {}) }) }));
    const { host, reports } = harness({ "t.a": load });
    expect(load).not.toHaveBeenCalled();
    await Promise.all([host.activate("t.a"), host.activate("t.a")]);
    await host.activate("t.a");
    expect(load).toHaveBeenCalledTimes(1);
    expect(host.state("t.a").state).toBe("active");
    expect(reports).toEqual([
      ["t.a", "activating", null],
      ["t.a", "active", null],
    ]);
  });

  it("disposes the ledger on deactivation, including what the plugin forgot", async () => {
    const deactivate = vi.fn();
    const { host, disposed } = harness({
      "t.a": async () => ({
        default: definePlugin({
          activate(ctx) {
            ctx.commands.register("t.a.one", () => {});
            const two = ctx.commands.register("t.a.two", () => {});
            two.dispose(); // disposed by hand: leaves the ledger
            ctx.track({ dispose: () => disposed.push("tracked") });
          },
          deactivate,
        }),
      }),
    });
    await host.activate("t.a");
    expect(host.ledgerSize("t.a")).toBe(2);
    expect(disposed).toEqual(["t.a.two"]);
    await host.deactivate("t.a");
    expect(deactivate).toHaveBeenCalled();
    expect(disposed).toEqual(["t.a.two", "tracked", "t.a.one"]); // reverse order
    expect(host.ledgerSize("t.a")).toBe(0);
    expect(host.state("t.a").state).toBe("inactive");
  });

  it("activates frontend dependencies first and dependents are deactivated with them", async () => {
    const order: string[] = [];
    const mod = (id: string): ModuleLoader => async () => ({ default: definePlugin({ activate: () => void order.push(id), deactivate: () => void order.push(`-${id}`) }) });
    const { host } = harness({ "t.base": mod("t.base"), "t.top": mod("t.top") }, [plugin("t.base"), plugin("t.top", { dependencies: ["t.base"] })]);
    await host.activate("t.top");
    expect(order).toEqual(["t.base", "t.top"]);
    await host.deactivate("t.base");
    expect(order).toEqual(["t.base", "t.top", "-t.top", "-t.base"]);
  });

  it("reloads a running in-realm half with its active dependents, and leaves inactive halves alone", async () => {
    const order: string[] = [];
    const mod = (id: string): ModuleLoader => async () => ({ default: definePlugin({ activate: () => void order.push(id), deactivate: () => void order.push(`-${id}`) }) });
    const { host } = harness(
      { "t.base": mod("t.base"), "t.mid": mod("t.mid"), "t.top": mod("t.top"), "t.idle": mod("t.idle") },
      [plugin("t.base"), plugin("t.mid", { dependencies: ["t.base"] }), plugin("t.top", { dependencies: ["t.mid"] }), plugin("t.idle")],
    );
    await host.activate("t.top");
    order.length = 0;
    expect(await host.reload("t.base")).toBe(true);
    expect(order.slice(0, 3)).toEqual(["-t.top", "-t.mid", "-t.base"]);
    expect(new Set(order.slice(3))).toEqual(new Set(["t.base", "t.mid", "t.top"]));
    expect(host.state("t.top").state).toBe("active");
    expect(await host.reload("t.idle")).toBe(false);
    expect(host.state("t.idle").state).toBe("inactive");
  });

  it("fails cleanly on errors and timeouts, and retries on the next activation", async () => {
    let fail = true;
    const err = vi.spyOn(console, "error").mockImplementation(() => {});
    const { host, reports, disposed } = harness({
      "t.bad": async () => ({
        default: definePlugin({
          activate(ctx) {
            ctx.commands.register("t.bad.x", () => {});
            if (fail) throw new Error("boom");
          },
        }),
      }),
      "t.slow": async () => ({ default: definePlugin({ activate: () => new Promise(() => {}) }) }),
      "t.nomod": undefined as unknown as ModuleLoader,
    });
    await expect(host.activate("t.bad")).rejects.toThrow(/boom/);
    expect(host.state("t.bad")).toEqual({ state: "failed", error: "boom" });
    expect(disposed).toEqual(["t.bad.x"]); // partial registrations rolled back
    expect(reports).toContainEqual(["t.bad", "failed", "boom"]);
    fail = false;
    await host.activate("t.bad");
    expect(host.state("t.bad").state).toBe("active");
    await expect(host.activate("t.slow")).rejects.toMatchObject({ code: "timeout" });
    err.mockRestore();
  });

  it("never loads disabled or invalid plugins; activates by event", async () => {
    const load = vi.fn(async () => ({ default: definePlugin({ activate() {} }) }));
    const { host } = harness({ "t.off": load, "t.start": load, "t.idle": load }, [
      plugin("t.off", { state: "disabled", activationEvents: ["onStartup"] }),
      plugin("t.start", { activationEvents: ["onStartup"] }),
      plugin("t.idle", { activationEvents: ["onStartupFinished"] }),
    ]);
    await host.activateByEvent("onStartup");
    expect(host.state("t.start").state).toBe("active");
    expect(host.state("t.idle").state).toBe("inactive");
    expect(host.state("t.off").state).toBe("inactive");
    await expect(host.activate("t.off")).rejects.toMatchObject({ code: "unavailable" });
    expect(load).toHaveBeenCalledTimes(1);
  });

  it("tears down halves whose plugin became unusable after a registry rebuild", async () => {
    const { host, reg } = harness({ "t.a": async () => ({ default: definePlugin({ activate() {} }) }) });
    await host.activate("t.a");
    reg.replace({ ...reg.snapshot, hash: "next", plugins: [plugin("t.a", { state: "disabled" })] });
    await host.reconcile();
    expect(host.state("t.a").state).toBe("inactive");
  });
});
