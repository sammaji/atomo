import { describe, expect, it } from "vitest";
import { REMOTE_ELEMENTS, checkValue, elementSpec, sanitizeProps, type PropRule } from "./spec";

const ICONS = new Set(["folder", "file"]);
const noHandle = () => false;

describe("remote vocabulary", () => {
  it("includes the editor, document, chart, diff, layout and collection elements", () => {
    for (const tag of ["atomo-code-editor", "atomo-markdown", "atomo-treemap", "atomo-sunburst", "atomo-diff-view", "atomo-split", "atomo-data-table", "atomo-toolbar", "atomo-tree", "atomo-list-box", "atomo-badge", "atomo-kbd", "atomo-tabs"]) {
      expect(elementSpec(tag), tag).toBeDefined();
    }
    // No element takes styling, markup or URLs.
    for (const spec of Object.values(REMOTE_ELEMENTS)) {
      for (const prop of Object.keys(spec.props)) expect(prop).not.toMatch(/^(className|style|href|src|html|dangerouslySetInnerHTML)$/i);
    }
  });

  it("bounds trees in nodes and depth and validates every node", () => {
    const rule = (REMOTE_ELEMENTS["atomo-treemap"].props as Record<string, PropRule>).root!;
    let deep: Record<string, unknown> = { id: "leaf", label: "l", value: 1 };
    for (let i = 0; i < 100; i++) deep = { id: `n${i}`, label: "n", value: 1, children: [deep] };
    let depth = 0;
    for (let n = checkValue(rule, deep, noHandle, ICONS) as { children?: unknown[] } | undefined; n?.children?.length; n = n.children[0] as never) depth++;
    expect(depth).toBe(64);
    const wide = { id: "r", label: "r", value: 1, children: Array.from({ length: 60_000 }, (_, i) => ({ id: String(i), label: "x", value: 1 })) };
    expect((checkValue(rule, wide, noHandle, ICONS) as { children: unknown[] }).children.length).toBe(50_000 - 1);
    expect(checkValue(rule, { id: "r", label: "r", value: "1" }, noHandle, ICONS)).toBeUndefined();
  });

  it("keeps table cells to text and numbers, and objects to their fields", () => {
    const props = sanitizeProps(
      REMOTE_ELEMENTS["atomo-data-table"],
      {
        rows: [{ id: "1", cells: { a: "x", b: 2, c: { html: "<b>" }, d: Infinity } }, { cells: {} }],
        sort: { column: "a", direction: "sideways" },
        defaultSort: { column: "a", direction: "desc", extra: 1 },
        selectedKeys: ["1", 2, "3"],
        className: "evil",
      },
      noHandle,
      ICONS,
    );
    expect(props).toEqual({ rows: [{ id: "1", cells: { a: "x", b: 2 } }], defaultSort: { column: "a", direction: "desc" }, selectedKeys: ["1", "3"] });
  });

  it("passes long documents whole but caps them", () => {
    const spec = REMOTE_ELEMENTS["atomo-markdown"];
    expect((sanitizeProps(spec, { source: "y".repeat(100_000) }, noHandle, ICONS).source as string).length).toBe(100_000);
    expect((sanitizeProps(spec, { source: "y".repeat(17 * 1024 * 1024) }, noHandle, ICONS).source as string).length).toBe(16 * 1024 * 1024);
  });
});
