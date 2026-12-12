import { describe, expect, it } from "vitest";
import { compileIconTheme, resolveTheme, safeTokens } from "./themes";

const themes = [
  { id: "t.auto", label: "Auto", kind: "auto" as const, light: "t.light", dark: "t.dark" },
  { id: "t.light", label: "Light", kind: "light" as const, tokens: { "--background": "#fff" } },
  { id: "t.dark", label: "Dark", kind: "dark" as const, tokens: { "--background": "#000" } },
];

describe("color themes", () => {
  it("auto follows the system scheme", () => {
    expect(resolveTheme(themes, "t.auto", true)).toEqual({ id: "t.auto", scheme: "dark", tokens: { "--background": "#000" } });
    expect(resolveTheme(themes, "t.auto", false)).toMatchObject({ scheme: "light", tokens: { "--background": "#fff" } });
  });
  it("explicit themes set their own scheme; unknown IDs fall back to auto", () => {
    expect(resolveTheme(themes, "t.dark", false)?.scheme).toBe("dark");
    expect(resolveTheme(themes, "nope", false)?.id).toBe("t.auto");
    expect(resolveTheme([], "x", false)).toBeNull();
  });
  it("only applies well-formed design tokens", () => {
    expect(safeTokens({ "--a": "red", color: "red", "--b": "red; background: url(x)", "--c": "url(http://x)" })).toEqual([["--a", "red"]]);
  });
});

describe("icon themes", () => {
  it("compiles lookups by name, extension and kind", () => {
    const lookup = compileIconTheme({ id: "i", label: "I", extensions: { png: "image" }, filenames: { Makefile: "code" }, folderNames: { Desktop: "desktop" }, colors: { image: "--color-image" } })!;
    expect(lookup("a.PNG", "file")).toEqual({ icon: "image", color: "--color-image" });
    expect(lookup("Makefile", "file").icon).toBe("code");
    expect(lookup("Desktop", "directory").icon).toBe("desktop");
    expect(lookup("x", "directory").icon).toBe("folder");
    expect(lookup("x.unknown", "file").icon).toBe("file");
    expect(lookup("a.png", "file")).toBe(lookup("b.png", "file")); // stable objects for memoized rows
  });
});
