import { describe, expect, it } from "vitest";
import { DEFAULT_SETTINGS, SETTING, readSettings, tabStateOf } from "./settings";

describe("settings", () => {
  it("falls back to defaults for missing or invalid values", () => {
    expect(readSettings(() => undefined)).toEqual(DEFAULT_SETTINGS);
    const bad: Record<string, unknown> = { [SETTING.defaultView]: "sideways", [SETTING.wrap]: "yes", [SETTING.autosaveDelay]: Number.NaN };
    expect(readSettings((k) => bad[k])).toEqual(DEFAULT_SETTINGS);
  });

  it("reads and clamps valid values", () => {
    const v: Record<string, unknown> = { [SETTING.defaultView]: "preview", [SETTING.autosave]: true, [SETTING.autosaveDelay]: 9999, [SETTING.lineNumbers]: false };
    expect(readSettings((k) => v[k])).toEqual({ ...DEFAULT_SETTINGS, defaultView: "preview", autosave: true, autosaveDelay: 300, lineNumbers: false });
  });

  it("reads tab state from a saved session defensively", () => {
    expect(tabStateOf(undefined)).toEqual({});
    expect(tabStateOf({ mode: "edit", previewSize: 321.6 })).toEqual({ mode: "edit", previewSize: 322 });
    expect(tabStateOf({ mode: "nope", previewSize: -5 })).toEqual({});
  });
});
