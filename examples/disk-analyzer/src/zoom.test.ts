import { describe, expect, it } from "vitest";
import { sampleTree } from "./fixtures";
import { indexUsage, removeNode } from "./tree";
import { breadcrumb, initialView, reduceView, revalidate, tableRowFor, type ViewState } from "./zoom";

const H = "file:///home";
const index = indexUsage(sampleTree());
const start = initialView(index);

describe("reduceView", () => {
  it("starts at the root with nothing selected", () => {
    expect(start).toEqual({ focusId: H, selectedId: null });
  });

  it("zooms in and out, dropping a selection outside the new focus", () => {
    let s = reduceView(index, start, { type: "select", id: `${H}/media/movie.mp4` });
    s = reduceView(index, s, { type: "focus", id: `${H}/projects` });
    expect(s).toEqual({ focusId: `${H}/projects`, selectedId: null });
    s = reduceView(index, s, { type: "select", id: `${H}/projects/lib` });
    s = reduceView(index, s, { type: "focus", id: `${H}/projects/lib` });
    expect(s).toEqual({ focusId: `${H}/projects/lib`, selectedId: `${H}/projects/lib` });
    s = reduceView(index, s, { type: "zoomOut" });
    s = reduceView(index, s, { type: "zoomOut" });
    expect(s.focusId).toBe(H);
    expect(reduceView(index, s, { type: "zoomOut" })).toBe(s);
  });

  it("ignores unknown IDs and returns the same state when nothing changes", () => {
    expect(reduceView(index, start, { type: "focus", id: "file:///nope" })).toBe(start);
    expect(reduceView(index, start, { type: "select", id: "file:///nope" })).toBe(start);
    expect(reduceView(index, start, { type: "select", id: null })).toBe(start);
  });

  it("opens folders with children and selects anything else", () => {
    expect(reduceView(index, start, { type: "open", id: `${H}/media` }).focusId).toBe(`${H}/media`);
    expect(reduceView(index, start, { type: "open", id: `${H}/notes.md` })).toEqual({ focusId: H, selectedId: `${H}/notes.md` });
    // Past the depth limit: nothing to zoom into.
    expect(reduceView(index, start, { type: "open", id: `${H}/deep` })).toEqual({ focusId: H, selectedId: `${H}/deep` });
  });

  it("shows a node from the insights: focus it or its parent and select it", () => {
    expect(reduceView(index, start, { type: "show", id: `${H}/projects/lib/target/lib.rlib` })).toEqual({
      focusId: `${H}/projects/lib/target`,
      selectedId: `${H}/projects/lib/target/lib.rlib`,
    });
    expect(reduceView(index, start, { type: "show", id: `${H}/projects/app` })).toEqual({ focusId: `${H}/projects/app`, selectedId: `${H}/projects/app` });
  });
});

describe("breadcrumb", () => {
  it("lists root to focus", () => {
    expect(breadcrumb(index, `${H}/projects/app/node_modules`).map((c) => c.label)).toEqual(["home", "projects", "app", "node_modules"]);
    expect(breadcrumb(index, H)).toEqual([{ id: H, label: "home" }]);
  });
});

describe("tableRowFor", () => {
  it("highlights the focus's child that holds the selection", () => {
    const s: ViewState = { focusId: H, selectedId: `${H}/projects/app/src/main.ts` };
    expect(tableRowFor(index, s)).toBe(`${H}/projects`);
    expect(tableRowFor(index, { focusId: `${H}/projects`, selectedId: `${H}/projects/lib` })).toBe(`${H}/projects/lib`);
    expect(tableRowFor(index, { focusId: `${H}/projects`, selectedId: `${H}/projects` })).toBeNull();
    expect(tableRowFor(index, { focusId: `${H}/projects`, selectedId: `${H}/media` })).toBeNull();
    expect(tableRowFor(index, start)).toBeNull();
  });
});

describe("revalidate", () => {
  it("keeps focus and selection that survive a rescan", () => {
    const s = { focusId: `${H}/media`, selectedId: `${H}/media/movie.mp4` };
    expect(revalidate(indexUsage(sampleTree()), s, index)).toEqual(s);
  });

  it("falls back to the nearest surviving ancestor after a removal", () => {
    const after = indexUsage(removeNode(index, `${H}/projects/app/node_modules`));
    const s = { focusId: `${H}/projects/app/node_modules/left-pad`, selectedId: `${H}/projects/app/node_modules/left-pad/index.js` };
    expect(revalidate(after, s, index)).toEqual({ focusId: `${H}/projects/app`, selectedId: null });
    expect(revalidate(after, s, null)).toEqual({ focusId: H, selectedId: null });
  });
});
