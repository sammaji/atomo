import { describe, expect, it, vi } from "vitest";
import { whenEngine } from "../test/fixtures";
import { ContextKeyService, configKeys } from "./context";

describe("context keys and when-clauses", () => {
  it("merges keys and evaluates clauses with the wasm engine", async () => {
    const ctx = new ContextKeyService(await whenEngine());
    ctx.patch({ "selection.count": 2, "pane.location.caps.write": true, "platform.os": "macos" });
    expect(ctx.evaluate("selection.count >= 1 && pane.location.caps.write")).toBe(true);
    ctx.set("pane.location.caps.write", false);
    expect(ctx.evaluate("selection.count >= 1 && pane.location.caps.write")).toBe(false);
    expect(ctx.evaluate(undefined)).toBe(true);
    expect(ctx.evaluate("")).toBe(true);
  });

  it("treats invalid clauses as false and compiles each clause once", async () => {
    const engine = await whenEngine();
    const compile = vi.spyOn(engine, "compile");
    const ctx = new ContextKeyService(engine);
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    expect(ctx.evaluate("selection.count >=")).toBe(false);
    expect(ctx.compile("a == 1")).toBe(ctx.compile("a == 1"));
    expect(compile.mock.calls.filter((c) => c[0] === "a == 1")).toHaveLength(1);
    warn.mockRestore();
    compile.mockRestore();
  });

  it("re-evaluates a watched clause only when one of its keys changes", async () => {
    const engine = await whenEngine();
    const ctx = new ContextKeyService(engine);
    ctx.patch({ "selection.count": 0, unrelated: 1 });
    const evalSpy = vi.spyOn(engine, "eval");
    const seen: boolean[] = [];
    const w = ctx.watch("selection.count > 0", (v) => seen.push(v));
    expect(w.value()).toBe(false);
    const before = evalSpy.mock.calls.length;
    ctx.set("unrelated", 2);
    ctx.set("other.key", "x");
    expect(evalSpy.mock.calls.length).toBe(before); // not re-evaluated
    ctx.set("selection.count", 3);
    expect(seen).toEqual([true]);
    ctx.set("selection.count", 4); // re-evaluated, value unchanged: no notification
    expect(seen).toEqual([true]);
    w.dispose();
    ctx.set("selection.count", 0);
    expect(seen).toEqual([true]);
    evalSpy.mockRestore();
  });

  it("notifies listeners once per patch with the changed keys only", () => {
    const ctx = new ContextKeyService(null);
    ctx.patch({ a: 1, b: ["x"] });
    const calls: string[][] = [];
    ctx.onDidChange(["a", "b", "c"], (changed) => calls.push([...changed]));
    ctx.patch({ a: 1, b: ["x"], c: true });
    ctx.patch({ a: 2, b: ["y"] });
    ctx.patch({ a: null });
    expect(calls).toEqual([["c"], ["a", "b"], ["a"]]);
    expect(ctx.get("a")).toBeUndefined();
  });

  it("evaluates a menu's clauses in one batch", async () => {
    const ctx = new ContextKeyService(await whenEngine());
    ctx.patch({ "selection.count": 1, "selection.kinds": ["file"] });
    const clauses = ["selection.count == 1", "'directory' in selection.kinds", "", "bad ==="].map((c) => ctx.compile(c));
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    expect(ctx.evaluateMany(clauses)).toEqual([true, false, true, false]);
    warn.mockRestore();
  });

  it("exposes settings as config.<key>", async () => {
    const ctx = new ContextKeyService(await whenEngine());
    ctx.patch(configKeys({ "workbench.showHidden": true, "x.obj": { a: 1 } }));
    expect(ctx.evaluate("config.workbench.showHidden")).toBe(true);
    expect(ctx.get("config.x.obj")).toBeUndefined();
  });
});
