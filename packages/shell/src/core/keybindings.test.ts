import { describe, expect, it } from "vitest";
import { command, plugin, registry, whenEngine } from "../test/fixtures";
import { ContextKeyService } from "./context";
import { eventToStroke, formatSequence, isTextEditingStroke, KeybindingService, parseSequence, parseStroke, platformKey, strokeId } from "./keybindings";

const key = (k: string, code: string, mods: Partial<{ ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean }> = {}, target: unknown = null) => ({
  key: k,
  code,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  metaKey: false,
  ...mods,
  target: target as EventTarget | null,
});

/** A minimal element for focus rules. */
const el = (tagName: string, inOverlay = false) => ({ tagName, type: "text", isContentEditable: false, closest: () => (inOverlay ? {} : null) });

describe("keybinding parsing", () => {
  it("parses modifiers, aliases and chords", () => {
    expect(parseStroke("cmd+shift+.", "macos")).toEqual({ ctrl: false, alt: false, shift: true, meta: true, key: "." });
    expect(parseStroke("mod+k", "macos")?.meta).toBe(true);
    expect(parseStroke("mod+k", "windows")?.ctrl).toBe(true);
    expect(parseStroke("ctrl+ArrowUp", "linux")?.key).toBe("up");
    expect(parseStroke("cmd+hyper+k", "macos")).toBeNull();
    expect(parseSequence("ctrl+k ctrl+s", "linux")?.map(strokeId)).toEqual(["ctrl+k", "ctrl+s"]);
  });

  it("picks the platform variant", () => {
    const b = { command: "x", key: "ctrl+l", mac: "cmd+l" };
    expect(platformKey(b, "macos")).toBe("cmd+l");
    expect(platformKey(b, "windows")).toBe("ctrl+l");
    expect(platformKey({ command: "x", mac: "cmd+o" }, "linux")).toBeNull();
  });

  it("normalizes events by physical key, independent of shift", () => {
    expect(strokeId(eventToStroke(key(">", "Period", { metaKey: true, shiftKey: true }))!)).toBe("shift+meta+.");
    expect(strokeId(eventToStroke(key("ArrowUp", "ArrowUp", { metaKey: true }))!)).toBe("meta+up");
    expect(strokeId(eventToStroke(key("K", "KeyK", { ctrlKey: true, shiftKey: true }))!)).toBe("ctrl+shift+k");
    expect(eventToStroke(key("Shift", "ShiftLeft"))).toBeNull();
  });

  it("formats labels per platform", () => {
    expect(formatSequence(parseSequence("cmd+shift+p", "macos")!, "macos")).toBe("⇧⌘P");
    expect(formatSequence(parseSequence("ctrl+shift+p", "windows")!, "windows")).toBe("Ctrl+Shift+P");
    expect(formatSequence(parseSequence("cmd+up", "macos")!, "macos")).toBe("⌘↑");
  });

  it("knows which combos belong to text editing", () => {
    expect(isTextEditingStroke(parseStroke("cmd+a", "macos")!)).toBe(true);
    expect(isTextEditingStroke(parseStroke("enter", "macos")!)).toBe(true);
    expect(isTextEditingStroke(parseStroke("cmd+t", "macos")!)).toBe(false);
  });
});

async function setup(platform: "macos" | "linux" = "macos") {
  const reg = registry({
    plugins: [plugin("t.p")],
    commands: ["t.p.open", "t.p.rename", "t.p.palette", "t.p.save", "t.p.newTab", "t.p.selectAll"].map((id) => command(id)),
    contributions: {
      "atomo.workbench/keymaps": [
        {
          plugin: "t.km",
          value: [
            {
              id: "t.km.base",
              label: "Base",
              bindings: [
                { command: "t.p.open", key: "enter", when: "focus.part == 'list'" },
                { command: "t.p.rename", key: "enter", when: "focus.part == 'list' && canRename" },
                { command: "t.p.missing", key: "cmd+m" },
                { command: "t.p.newTab", mac: "cmd+t", key: "ctrl+t" },
                { command: "t.p.selectAll", key: "cmd+a", linux: "ctrl+a" },
                { command: "t.p.save", key: "cmd+k cmd+s", linux: "ctrl+k ctrl+s" },
              ],
            },
          ],
        },
      ],
      "atomo.workbench/keybindings": [{ plugin: "t.p", value: [{ command: "t.p.palette", key: "cmd+shift+p", linux: "ctrl+shift+p", args: { prefix: ">" } }] }],
    },
  });
  const ctx = new ContextKeyService(await whenEngine());
  const ran: Array<[string, unknown]> = [];
  const kb = new KeybindingService(platform, ctx, (c, a) => ran.push([c, a]));
  const settings = new Map<string, unknown>();
  kb.rebuild(reg, { get: <T,>(k: string) => settings.get(k) as T | undefined });
  return { ctx, kb, ran, reg, settings };
}

describe("keybinding dispatch", () => {
  it("skips bindings to undeclared commands and labels the rest", async () => {
    const { kb } = await setup();
    expect(kb.all().some((b) => b.command === "t.p.missing")).toBe(false);
    expect(kb.label("t.p.palette")).toBe("⇧⌘P");
    expect(kb.label("t.p.newTab")).toBe("⌘T");
  });

  it("runs the last enabled binding (later wins) with its args", async () => {
    const { ctx, kb, ran } = await setup();
    ctx.patch({ "focus.part": "list", canRename: false });
    expect(kb.dispatch(key("Enter", "Enter", {}, el("DIV")))).toBe(true);
    ctx.set("canRename", true);
    kb.dispatch(key("Enter", "Enter", {}, el("DIV")));
    kb.dispatch(key("P", "KeyP", { metaKey: true, shiftKey: true }, el("DIV")));
    expect(ran).toEqual([
      ["t.p.open", undefined],
      ["t.p.rename", undefined],
      ["t.p.palette", { prefix: ">" }],
    ]);
  });

  it("does not steal typing from inputs or keys from menus", async () => {
    const { ctx, kb, ran } = await setup();
    ctx.patch({ "focus.part": "input" });
    expect(kb.dispatch(key("a", "KeyA", { metaKey: true }, el("INPUT")))).toBe(false); // ⌘A selects text
    expect(kb.dispatch(key("Enter", "Enter", {}, el("INPUT")))).toBe(false); // focus-aware when-clause is false
    expect(kb.dispatch(key("t", "KeyT", { metaKey: true }, el("INPUT")))).toBe(true); // ⌘T still opens a tab
    expect(kb.dispatch(key("t", "KeyT", { metaKey: true }, el("DIV", true)))).toBe(false); // inside a menu/dialog
    expect(ran.map((r) => r[0])).toEqual(["t.p.newTab"]);
  });

  it("handles chords and abandons them on a wrong second key", async () => {
    const { kb, ran } = await setup("linux");
    expect(kb.dispatch(key("k", "KeyK", { ctrlKey: true }, el("DIV")), 1000)).toBe(true);
    expect(ran).toEqual([]);
    expect(kb.dispatch(key("s", "KeyS", { ctrlKey: true }, el("DIV")), 1200)).toBe(true);
    expect(ran.map((r) => r[0])).toEqual(["t.p.save"]);
    kb.dispatch(key("k", "KeyK", { ctrlKey: true }, el("DIV")), 2000);
    expect(kb.dispatch(key("x", "KeyX", { ctrlKey: true }, el("DIV")), 2100)).toBe(true); // swallowed
    kb.dispatch(key("k", "KeyK", { ctrlKey: true }, el("DIV")), 3000);
    kb.dispatch(key("s", "KeyS", { ctrlKey: true }, el("DIV")), 9000); // too late
    expect(ran.map((r) => r[0])).toEqual(["t.p.save"]);
  });

  it("applies user overrides and removals from workbench.keybindings", async () => {
    const { kb, reg, settings, ran } = await setup();
    settings.set("workbench.keybindings", [{ command: "-t.p.newTab" }, { command: "t.p.open", key: "cmd+o" }]);
    kb.rebuild(reg, { get: <T,>(k: string) => settings.get(k) as T | undefined });
    expect(kb.label("t.p.newTab")).toBeNull();
    kb.dispatch(key("o", "KeyO", { metaKey: true }, el("DIV")));
    expect(ran.map((r) => r[0])).toEqual(["t.p.open"]);
  });
});
