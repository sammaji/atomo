import { describe, expect, it } from "vitest";
import { highlight, pushRecent, rank, route, type PaletteItem } from "./model";

const providers = [
  { id: "c", prefix: ">", title: "Commands" },
  { id: "f", prefix: "/", title: "Folders" },
  { id: "t", prefix: "@", title: "Tabs" },
  { id: "x", prefix: "@@", title: "Longer" },
];

const item = (label: string, extra: Partial<PaletteItem> = {}): PaletteItem => ({ id: label, label, run() {}, ...extra });

describe("palette routing", () => {
  it("routes by prefix, longest first", () => {
    expect(route(">split", providers).active?.id).toBe("c");
    expect(route(">  split", providers).query).toBe("split");
    expect(route("/Users", providers).active?.id).toBe("f");
    expect(route("@@x", providers).active?.id).toBe("x");
    expect(route("@x", providers).active?.id).toBe("t");
  });

  it("falls back to the default provider without a prefix", () => {
    const r = route("split", providers);
    expect(r.active).toBeNull();
    expect(r.providers.map((p) => p.id)).toEqual(["c"]);
    expect(r.query).toBe("split");
  });
});

describe("palette ranking", () => {
  it("orders by fuzzy score and drops non-matches", () => {
    const r = rank([item("Toggle Sidebar"), item("Split Pane"), item("Close Pane")], "split");
    expect(r.map((x) => x.item.label)).toEqual(["Split Pane"]);
  });

  it("keeps always-shown items and boosts on empty queries", () => {
    expect(rank([item("a"), item("Go to /x", { alwaysShow: true })], "zzz").map((x) => x.item.label)).toEqual(["Go to /x"]);
    expect(rank([item("a"), item("b", { boost: 2 })], "").map((x) => x.item.label)).toEqual(["b", "a"]);
  });

  it("highlights matched runs", () => {
    expect(highlight("Split", [0, 1])).toEqual([
      { text: "Sp", hit: true },
      { text: "lit", hit: false },
    ]);
  });

  it("keeps an MRU list", () => {
    expect(pushRecent(["a", "b", "c"], "c", 3)).toEqual(["c", "a", "b"]);
    expect(pushRecent(["a", "b"], "z", 2)).toEqual(["z", "a"]);
  });
});
