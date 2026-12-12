import { describe, expect, it } from "vitest";
import type { RegistrySnapshot } from "@atomo/sdk";
import { fieldErrors, isModified, matchesSetting, needsJsonEditor, parseJson, settingEntries, settingsPages, shownValue, stage, stageDefaults, valuesByPlugin } from "./model";

const snapshot = {
  hash: "x",
  plugins: [
    { id: "atomo.workbench", displayName: "Workbench" },
    { id: "atomo.palette", displayName: "Command Palette", description: "Commands and places" },
    { id: "atomo.theming", displayName: "Theming" },
  ],
  extensionPoints: [],
  contributions: {},
  commands: [],
  settings: {
    "workbench.showHidden": { plugin: "atomo.workbench", schema: { type: "boolean", title: "Show hidden files" }, default: false },
    "workbench.slots": { plugin: "atomo.workbench", schema: { type: "object" }, default: {} },
    "theming.colorTheme": { plugin: "atomo.theming", schema: { type: "string" }, default: "auto" },
    "palette.recentLimit": { plugin: "atomo.palette", schema: { type: "integer", title: "Recent locations" }, default: 30 },
  },
} as unknown as RegistrySnapshot;

const entries = settingEntries(snapshot);
const entry = (key: string) => entries.find((e) => e.key === key)!;

describe("settings pages", () => {
  it("puts window settings on General and gives every other plugin its own page", () => {
    const pages = settingsPages(snapshot);
    expect(pages.map((p) => p.id)).toEqual(["general", "atomo.palette"]);
    expect(pages[0]!.entries.map((e) => e.key)).toEqual(["workbench.showHidden", "workbench.slots", "theming.colorTheme"]);
    expect(pages[0]!.plugins).toEqual(["atomo.workbench", "atomo.theming"]);
    expect(pages[1]).toMatchObject({ title: "Command Palette", description: "Commands and places" });
  });

  it("searches keys, titles and descriptions", () => {
    expect(entries.filter((e) => matchesSetting(e, "hidden files")).map((e) => e.key)).toEqual(["workbench.showHidden"]);
    expect(entries.filter((e) => matchesSetting(e, "palette.recent"))).toHaveLength(1);
  });

  it("uses a JSON editor only where the form can't", () => {
    expect(needsJsonEditor({ type: "object" })).toBe(true);
    expect(needsJsonEditor({ type: "array", items: { type: "string" } })).toBe(false);
    expect(needsJsonEditor({ type: "array", items: { type: "object" } })).toBe(true);
    expect(needsJsonEditor({ type: "boolean" })).toBe(false);
  });
});

describe("staged edits", () => {
  const hidden = entry("workbench.showHidden");

  it("stages changes, drops edits back to the saved value and resets to defaults with null", () => {
    let draft = stage({}, hidden, true, undefined);
    expect(draft).toEqual({ "workbench.showHidden": true });
    expect(shownValue(hidden, undefined, draft)).toBe(true);
    expect(stage(draft, hidden, false, undefined)).toEqual({});
    draft = stage({}, hidden, false, true);
    expect(draft).toEqual({ "workbench.showHidden": null });
    expect(shownValue(hidden, true, draft)).toBe(false);
    expect(stage({}, hidden, undefined, true)).toEqual({ "workbench.showHidden": null });
  });

  it("stages a reset of every modified setting and groups values per plugin", () => {
    const saved: Record<string, unknown> = { "workbench.showHidden": true, "palette.recentLimit": 30 };
    const draft = { ...stageDefaults(entries, (k) => saved[k]), "palette.recentLimit": 10 };
    expect(draft).toEqual({ "workbench.showHidden": null, "palette.recentLimit": 10 });
    expect(Object.fromEntries(valuesByPlugin(entries, draft))).toEqual({
      "atomo.workbench": { "workbench.showHidden": null },
      "atomo.palette": { "palette.recentLimit": 10 },
    });
  });

  it("reads per-field errors of invalid_settings only", () => {
    expect(fieldErrors({ code: "invalid_settings", message: "x", data: { errors: { "a.b": "Must be a number", c: 3 } } })).toEqual({ "a.b": "Must be a number" });
    expect(fieldErrors({ code: "forbidden", data: { errors: { a: "x" } } })).toBeNull();
    expect(fieldErrors(null)).toBeNull();
  });

  it("detects modified values and parses JSON safely", () => {
    expect(isModified({ a: 1 }, { a: 1 })).toBe(false);
    expect(isModified(true, false)).toBe(true);
    expect(parseJson('{"a":1}')).toEqual({ ok: true, value: { a: 1 } });
    expect(parseJson("alert(1)").ok).toBe(false);
  });
});
