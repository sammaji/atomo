import { describe, expect, it } from "vitest";
import { inlineEditKeyAction } from "./inlineEdit";

describe("inline edit keys", () => {
  it("commits on Enter and Tab, cancels on Escape, ignores the rest", () => {
    expect(inlineEditKeyAction("Enter")).toBe("commit");
    expect(inlineEditKeyAction("Tab")).toBe("commit");
    expect(inlineEditKeyAction("Escape")).toBe("cancel");
    expect(inlineEditKeyAction("a")).toBeNull();
    expect(inlineEditKeyAction("Backspace")).toBeNull();
  });

  it("never commits while an IME composes", () => {
    expect(inlineEditKeyAction("Enter", true)).toBeNull();
    expect(inlineEditKeyAction("Escape", true)).toBeNull();
  });
});
