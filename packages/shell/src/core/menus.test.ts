import { describe, expect, it } from "vitest";
import { command, plugin, registry, whenEngine } from "../test/fixtures";
import { ContextKeyService } from "./context";
import { compareGroups, MenuService, type BuiltMenuEntry } from "./menus";

const labels = (items: BuiltMenuEntry[]) => items.map((i) => (i.kind === "separator" ? "---" : i.kind === "submenu" ? `${i.title}>` : i.title));

async function setup() {
  const reg = registry({
    plugins: [plugin("a.one", { displayName: "One" }), plugin("b.two", { displayName: "Two" })],
    commands: [
      command("a.one.open", { title: "Open" }),
      command("a.one.copy", { title: "Copy" }),
      command("a.one.rename", { title: "Rename", enablement: "selection.count == 1" }),
      command("b.two.zip", { title: "Compress", plugin: "b.two" }),
      command("b.two.tag", { title: "Tag", plugin: "b.two" }),
    ],
    contributions: {
      "atomo.workbench/menus": [
        {
          plugin: "a.one",
          value: {
            "resource/context": [
              { command: "a.one.copy", group: "9_cutcopypaste", order: 1 },
              { command: "a.one.open", group: "navigation" },
              { command: "a.one.rename", group: "10_edit" },
              { command: "a.one.missing", group: "navigation" },
              { submenu: "a.one.more", title: "More", group: "z_more" },
            ],
            "a.one.more": [{ command: "b.two.tag" }],
          },
        },
        {
          plugin: "b.two",
          value: {
            "resource/context": [
              { command: "b.two.zip", group: "9_cutcopypaste", order: 0, when: "selection.allFiles" },
              { command: "b.two.tag", title: "Add Tag…", group: "10_edit", when: "selection.count > 0" },
            ],
          },
        },
      ],
    },
  });
  const ctx = new ContextKeyService(await whenEngine());
  const menus = new MenuService(reg, ctx, (c) => (c === "a.one.copy" ? "⌘C" : null));
  return { ctx, menus };
}

describe("menus", () => {
  it("orders groups: navigation first, then by number, then by name, ungrouped last", () => {
    const groups = ["", "z_more", "10_edit", "9_cutcopypaste", "navigation", "2_a"];
    expect([...groups].sort(compareGroups)).toEqual(["navigation", "2_a", "9_cutcopypaste", "10_edit", "z_more", ""]);
  });

  it("groups with separators, orders within groups, skips undeclared commands", async () => {
    const { ctx, menus } = await setup();
    ctx.patch({ "selection.count": 1, "selection.allFiles": true });
    expect(labels(menus.build("resource/context"))).toEqual(["Open", "---", "Compress", "Copy", "---", "Add Tag…", "Rename", "---", "More>"]);
  });

  it("evaluates when-clauses and enablement at open time", async () => {
    const { ctx, menus } = await setup();
    ctx.patch({ "selection.count": 2, "selection.allFiles": false });
    const items = menus.build("resource/context");
    expect(labels(items)).toEqual(["Open", "---", "Copy", "---", "Add Tag…", "Rename", "---", "More>"]);
    const rename = items.find((i) => i.kind === "command" && i.command === "a.one.rename");
    expect(rename && rename.kind === "command" && rename.enabled).toBe(false);
  });

  it("attributes items to their plugin and carries shortcuts", async () => {
    const { ctx, menus } = await setup();
    ctx.patch({ "selection.count": 1, "selection.allFiles": true });
    const items = menus.build("resource/context");
    const zip = items.find((i) => i.kind === "command" && i.command === "b.two.zip");
    const copy = items.find((i) => i.kind === "command" && i.command === "a.one.copy");
    expect(zip).toMatchObject({ attribution: "Two", plugin: "b.two" });
    expect(copy).toMatchObject({ shortcut: "⌘C", attribution: "One" });
    const sub = items.find((i) => i.kind === "submenu");
    expect(sub && sub.kind === "submenu" && labels(sub.items)).toEqual(["Tag"]);
  });

  it("drops empty submenus and unknown menus", async () => {
    const { ctx, menus } = await setup();
    expect(menus.build("nope")).toEqual([]);
    ctx.patch({ "selection.count": 0 });
    expect(labels(menus.build("a.one.more"))).toEqual(["Tag"]);
  });

  it("builds a 300-item menu quickly (precompiled clauses)", async () => {
    const commands = Array.from({ length: 300 }, (_, i) => command(`p.x.c${i}`, { title: `Item ${i}`, plugin: "p.x", enablement: i % 2 ? "selection.count > 0" : undefined }));
    const reg = registry({
      plugins: [plugin("p.x")],
      commands,
      contributions: { "atomo.workbench/menus": [{ plugin: "p.x", value: { m: commands.map((c, i) => ({ command: c.id, group: `${i % 10}_g`, when: `selection.count >= ${i % 3}` })) } }] },
    });
    const ctx = new ContextKeyService(await whenEngine());
    ctx.patch({ "selection.count": 1 });
    const menus = new MenuService(reg, ctx, () => null);
    menus.build("m"); // warm: compile once
    const t0 = performance.now();
    for (let i = 0; i < 20; i++) {
      ctx.set("selection.count", i % 3);
      menus.build("m");
    }
    expect((performance.now() - t0) / 20).toBeLessThan(50);
  });
});
