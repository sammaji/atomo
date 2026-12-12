import { readFileSync } from "node:fs";
import { beforeAll, describe, expect, it } from "vitest";

import { loadWhenEngine, WhenEngine, WhenSyntaxError, type WhenContext } from "../src/index";

// The same table crates/atomo-when/tests/parity.rs runs natively.
interface Table {
  context: WhenContext;
  eval: { expr: string; ctx?: WhenContext; expected: boolean }[];
  errors: { expr: string; position: number }[];
}
const table: Table = JSON.parse(
  readFileSync(new URL("../../../crates/atomo-when/tests/cases.json", import.meta.url), "utf8"),
);
const wasmBytes = readFileSync(new URL("../wasm/atomo_when.wasm", import.meta.url));

let engine: WhenEngine;
beforeAll(async () => {
  engine = await loadWhenEngine(wasmBytes);
});

describe("parity table", () => {
  it.each(table.eval)("$expr → $expected", ({ expr, ctx, expected }) => {
    engine.setContext(ctx ?? table.context);
    expect(engine.eval(engine.compile(expr))).toBe(expected);
  });

  it.each(table.errors)("$expr fails at byte $position", ({ expr, position }) => {
    let err: unknown;
    try {
      engine.compile(expr);
    } catch (e) {
      err = e;
    }
    expect(err).toBeInstanceOf(WhenSyntaxError);
    expect((err as WhenSyntaxError).bytePosition).toBe(position);
  });

  it("evalMany agrees with eval over the shared context", () => {
    engine.setContext(table.context);
    const cases = table.eval.filter((c) => !c.ctx);
    const results = engine.evalMany(cases.map((c) => engine.compile(c.expr)));
    expect(results).toEqual(cases.map((c) => c.expected));
  });
});

describe("WhenEngine", () => {
  it("caches programs by source and reports keys", () => {
    const p = engine.compile("b.x && a || 'q' in c-d");
    expect(engine.compile("b.x && a || 'q' in c-d")).toBe(p);
    expect(p.keys).toEqual(["b.x", "a", "c-d"]);
    expect(engine.compile("true").keys).toEqual([]);
  });

  it("converts error positions to UTF-16 offsets", () => {
    const src = "a == '😀é' @";
    try {
      engine.compile(src);
      expect.unreachable();
    } catch (e) {
      const err = e as WhenSyntaxError;
      expect(err.bytePosition).toBe(14);
      expect(src[err.position]).toBe("@");
      expect(err.source).toBe(src);
    }
  });

  it("patches the context; null and undefined delete keys", () => {
    const p = engine.compile("x == 1 && y");
    engine.setContext({ x: 1, y: true });
    expect(engine.eval(p)).toBe(true);
    engine.patchContext({ y: undefined });
    expect(engine.eval(p)).toBe(false);
    engine.patchContext({ y: "yes" });
    expect(engine.eval(p)).toBe(true);
    engine.patchContext({ x: null });
    expect(engine.eval(p)).toBe(false);
  });

  it("release and dispose free programs and invalidate them", () => {
    const p = engine.compile("released.key");
    engine.release(p);
    expect(() => engine.eval(p)).toThrow(/released/);
    const q = engine.compile("released.key");
    expect(q).not.toBe(p);
    engine.dispose();
    expect(() => engine.evalMany([q])).toThrow();
    expect(engine.eval(engine.compile("true"))).toBe(true);
  });

  it("rejects programs from another engine", async () => {
    const other = await loadWhenEngine(new WebAssembly.Module(wasmBytes));
    expect(() => engine.eval(other.compile("true"))).toThrow(/another engine/);
  });

  it("loads from a Response (browser path)", async () => {
    const res = new Response(wasmBytes, { headers: { "Content-Type": "application/wasm" } });
    const e = await loadWhenEngine(res);
    e.setContext({ "platform.os": "macos" });
    expect(e.eval(e.compile("platform.os == 'macos'"))).toBe(true);
  });

  it("survives memory growth across many compiles and large contexts", () => {
    const big: Record<string, string> = {};
    for (let i = 0; i < 20000; i++) big[`k.${i}`] = "v".repeat(32);
    engine.setContext(big);
    const ps = Array.from({ length: 500 }, (_, i) => engine.compile(`k.${i} == '${"v".repeat(32)}'`));
    expect(engine.evalMany(ps).every(Boolean)).toBe(true);
  });
});
