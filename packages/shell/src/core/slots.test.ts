import { describe, expect, it } from "vitest";
import { registry } from "../test/fixtures";
import { collectCandidates, slotItems } from "./slots";

const reg = registry({
  contributions: {
    "atomo.workbench/views": [
      { plugin: "a.git", value: [{ id: "a.git.history", title: "History", slot: "panel", order: 2 }, { id: "a.git.status", title: "Git", slot: "sidebar.primary", order: 50 }] },
      { plugin: "b.img", value: [{ id: "b.img.histogram", title: "Histogram", slot: "inspector" }, { id: "b.img.exif", title: "EXIF", slot: "inspector", order: 1 }] },
    ],
    "atomo.workbench/sidebarSections": [
      { plugin: "atomo.places", value: [{ id: "atomo.places.favorites", title: "Favorites", order: 10, component: true }, { id: "atomo.places.benchmarks", title: "Benchmarks", order: 90, items: [] }] },
    ],
    "atomo.workbench/toolbarItems": [{ plugin: "w", value: [{ id: "w.search", group: "search" }, { id: "w.back", group: "navigation", order: 1 }, { id: "w.path", group: "location", component: true }] }],
    "atomo.workbench/statusBarItems": [{ plugin: "s", value: [{ id: "s.low", alignment: "left", priority: 1 }, { id: "s.high", alignment: "left", priority: 100 }, { id: "s.right", alignment: "right" }] }],
  },
});
const candidates = collectCandidates(reg);
const ids = (slot: string, setting?: Parameters<typeof slotItems>[2]) => slotItems(candidates, slot, setting).map((i) => i.id);

describe("slot contents", () => {
  it("uses declared slots and default order", () => {
    expect(ids("sidebar.primary")).toEqual(["atomo.places.favorites", "a.git.status", "atomo.places.benchmarks"]);
    expect(ids("inspector")).toEqual(["b.img.exif", "b.img.histogram"]);
    expect(ids("toolbar")).toEqual(["w.back", "w.path", "w.search"]);
    expect(ids("statusbar")).toEqual(["s.high", "s.low", "s.right"]);
  });

  it("honours workbench.slots order and hidden, by contribution or plugin ID", () => {
    const setting = { "sidebar.primary": { order: ["atomo.places.benchmarks", "a.git"], hidden: ["atomo.places.favorites"] } };
    expect(ids("sidebar.primary", setting)).toEqual(["atomo.places.benchmarks", "a.git.status"]);
    expect(ids("inspector", { inspector: { hidden: ["b.img"] } })).toEqual([]);
  });

  it("moves a contribution to the slot whose order lists it", () => {
    const setting = { inspector: { order: ["a.git.history"] } };
    expect(ids("inspector", setting)).toEqual(["a.git.history", "b.img.exif", "b.img.histogram"]);
    expect(ids("panel", setting)).toEqual([]);
  });

  it("marks declarative vs component items", () => {
    const items = slotItems(candidates, "sidebar.primary", undefined);
    expect(items.find((i) => i.id === "atomo.places.benchmarks")).toMatchObject({ component: false, kind: "sidebarSection" });
    expect(items.find((i) => i.id === "atomo.places.favorites")).toMatchObject({ component: true, plugin: "atomo.places" });
  });
});
