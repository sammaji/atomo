import { describe, expect, it } from "vitest";
import { MalformedRecords, sanitizeRecords } from "./sanitize";

const fn = (id: number) => ({ __atomoFn: id });
const el = (id: string, element: string, extra: Record<string, unknown> = {}) => ({ id, type: 1, element, properties: {}, attributes: {}, eventListeners: {}, children: [], ...extra });

describe("remote mutation gate", () => {
  it("keeps allowlisted elements with valid props and events, drops the rest", () => {
    const [record] = sanitizeRecords(
      [
        [
          0,
          "~",
          el("1", "atomo-button", {
            properties: { variant: "primary", isDisabled: "yes", className: "evil", style: "color:red", dangerouslySetInnerHTML: { __html: "<b>x</b>" }, icon: "not-an-icon", "aria-label": "Go" },
            attributes: { onclick: "alert(1)", class: "evil" },
            eventListeners: { press: fn(3), click: fn(4), change: "nope" },
            children: [{ id: "2", type: 3, data: "Go" }],
          }),
          0,
        ],
      ],
      () => undefined,
    ) as Array<[number, string, Record<string, unknown>, number]>;
    const node = record![2];
    expect(node.element).toBe("atomo-button");
    expect(node.properties).toEqual({ variant: "primary", "aria-label": "Go" });
    expect(node.attributes).toEqual({});
    expect(node.eventListeners).toEqual({ press: fn(3) });
    expect(node.children).toEqual([{ id: "2", type: 3, data: "Go" }]);
  });

  it("turns unknown elements into inert placeholders that keep indices", () => {
    const out = sanitizeRecords(
      [[0, "~", el("1", "div", { attributes: { style: "x" }, properties: { innerHTML: "<img onerror=1>" }, children: [el("2", "script"), { id: "3", type: 3, data: "RAW" }] }), 0]],
      () => undefined,
    ) as Array<[number, string, Record<string, unknown>, number]>;
    const node = out[0]![2];
    expect(node.element).toBe("atomo-dropped");
    expect(node.properties).toEqual({});
    expect((node.children as Array<{ element?: string }>)[0]!.element).toBe("atomo-dropped");
  });

  it("validates property updates against the target element, including elements inserted in the same batch", () => {
    const tags: Record<string, string> = { "5": "atomo-text", "6": "atomo-dropped" };
    const out = sanitizeRecords(
      [
        [0, "~", el("9", "atomo-progress"), 0],
        [3, "9", "value", 2, 1],
        [3, "5", "tone", "danger"],
        [3, "5", "tone", "chartreuse", 1],
        [3, "5", "style", "color:red", 1],
        [3, "5", "class", "evil", 2],
        [3, "6", "anything", "x", 1],
        [3, "5", "press", fn(1), 3],
        [3, "9", "press", fn(1), 3],
        [2, "7", "x".repeat(20_000)],
        [1, "~", 0],
      ],
      (id) => tags[id],
    );
    expect(out).toEqual([
      [0, "~", expect.objectContaining({ id: "9", element: "atomo-progress" }), 0],
      [3, "9", "value", 1, 1], // clamped to 0..1
      [3, "5", "tone", "danger", 1],
      [3, "5", "tone", undefined, 1], // invalid value clears the prop
      [2, "7", "x".repeat(10_000)],
      [1, "~", 0],
    ]);
  });

  it("only accepts design-token colors and known icons", () => {
    const out = sanitizeRecords(
      [
        [0, "~", el("1", "atomo-icon", { properties: { name: "folder", color: "var(--color-accent)", size: 999 } }), 0],
        [0, "~", el("2", "atomo-icon", { properties: { name: "../x", color: "url(https://e.com/x)" } }), 1],
      ],
      () => undefined,
    ) as Array<[number, string, Record<string, unknown>, number]>;
    expect(out[0]![2].properties).toEqual({ name: "folder", color: "var(--color-accent)", size: 64 });
    expect(out[1]![2].properties).toEqual({});
  });

  it("accepts a data source only with a function handle", () => {
    const out = sanitizeRecords(
      [
        [0, "~", el("1", "atomo-data-list", { properties: { source: { count: 1e12, rows: fn(2), extra: 1 }, "aria-label": "L" } }), 0],
        [0, "~", el("2", "atomo-data-list", { properties: { source: { count: 3, rows: "function(){}" } } }), 1],
      ],
      () => undefined,
    ) as Array<[number, string, Record<string, unknown>, number]>;
    expect(out[0]![2].properties).toEqual({ source: { count: 10_000_000, version: 0, rows: fn(2) }, "aria-label": "L" });
    expect(out[1]![2].properties).toEqual({});
  });

  it("rejects malformed batches", () => {
    for (const bad of [null, {}, [[9, "1"]], [[0, "~", { id: "1", type: 7 }, 0]], [[0, "~", el("1", "atomo-text"), -1]], [[1, 5, 0]], [[2, "1", { toString: 1 }]]]) {
      expect(() => sanitizeRecords(bad, () => undefined)).toThrow(MalformedRecords);
    }
    const deep: Record<string, unknown> = el("0", "atomo-stack");
    let cur = deep;
    for (let i = 1; i < 100; i++) {
      const child = el(String(i), "atomo-stack");
      cur.children = [child];
      cur = child;
    }
    expect(() => sanitizeRecords([[0, "~", deep, 0]], () => undefined)).toThrow(/too deep/);
  });
});
