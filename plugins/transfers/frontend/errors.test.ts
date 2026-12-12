import { describe, expect, it } from "vitest";
import { invalidNameReason, opErrorText } from "./errors";

describe("operation error codes → friendly text", () => {
  it("maps rename errors with the name", () => {
    expect(opErrorText("alreadyExists", "raw", { name: "a.txt" }).message).toBe("The name “a.txt” is already taken.");
    expect(opErrorText("invalidName", "raw", { name: "a/b" }).message).toBe("“a/b” can’t be used as a name.");
    expect(opErrorText("permissionDenied", "EACCES /x").message).toBe("You don’t have permission to do that.");
  });

  it("attributes vetoes to the plugin and hook", () => {
    const t = opErrorText("vetoed", "vetoed by …", {
      veto: { hook: "atomo.ops.protectedFolders", plugin: "atomo.ops", reason: "~/Taxes is protected" },
      pluginName: (id) => (id === "atomo.ops" ? "Operations" : id),
    });
    expect(t.message).toBe("Blocked by Operations");
    expect(t.detail).toBe("~/Taxes is protected (hook atomo.ops.protectedFolders)");
    expect(opErrorText("vetoed", "vetoed by x").message).toBe("A plugin blocked this operation.");
  });

  it("hides cancellations and falls back to the kernel message", () => {
    expect(opErrorText("cancelled", "").show).toBe(false);
    expect(opErrorText("somethingNew", "disk on fire")).toEqual({ show: true, message: "The operation failed.", detail: "disk on fire" });
  });
});

describe("local name validation", () => {
  it("rejects empty, dot names, separators and control characters", () => {
    expect(invalidNameReason("", "macos")).toBe("empty");
    expect(invalidNameReason("  ", "macos")).toBe("empty");
    expect(invalidNameReason("..", "macos")).toBe("reserved");
    expect(invalidNameReason("a/b", "macos")).toBe("separator");
    expect(invalidNameReason("a\tb", "linux")).toBe("control");
    expect(invalidNameReason("report.txt", "macos")).toBeNull();
  });

  it("applies Windows rules only on Windows", () => {
    expect(invalidNameReason("a:b", "macos")).toBeNull();
    expect(invalidNameReason("a:b", "windows")).toBe("windows");
    expect(invalidNameReason("trailing.", "windows")).toBe("windows");
  });
});
