import { describe, expect, it } from "vitest";
import { renameSelection, renameTarget } from "./names";

describe("rename field", () => {
  it("selects the name without its extension (Finder)", () => {
    expect(renameSelection("report.final.pdf", false)).toEqual([0, 12]);
    expect(renameSelection("README", false)).toEqual([0, 6]);
    expect(renameSelection(".bashrc", false)).toEqual([0, 7]);
  });

  it("selects folder names entirely, dots included", () => {
    expect(renameSelection("photos.2024", true)).toEqual([0, 11]);
  });

  it("commits only a real change; cancel and clearing keep the old name", () => {
    expect(renameTarget("a.txt", undefined)).toBeNull(); // Escape
    expect(renameTarget("a.txt", "a.txt")).toBeNull();
    expect(renameTarget("a.txt", "")).toBeNull();
    expect(renameTarget("a.txt", "b.txt")).toBe("b.txt");
    expect(renameTarget("a.txt", "b\n.txt")).toBe("b.txt");
  });
});
