import { describe, expect, it } from "vitest";
import { kindsText, summarize } from "./summary";

const row = (name: string, kind: "file" | "directory" = "file", size = 0) => ({ name, kind, size });

describe("summarize", () => {
  it("counts files and folders, totals file bytes and groups kinds", () => {
    const s = summarize([row("a.jpg", "file", 1000), row("b.JPG", "file", 500), row("src", "directory", 4096), row("notes.txt", "file", 10)], 4);
    expect(s).toMatchObject({ count: 4, known: 4, files: 3, folders: 1, bytes: 1510 });
    expect(s.kinds).toEqual([
      { label: "JPG image", count: 2 },
      { label: "Folder", count: 1 },
      { label: "TXT file", count: 1 },
    ]);
    expect(kindsText(s.kinds)).toBe("2 JPG images, 1 Folder and 1 TXT file");
  });

  it("keeps the selection count when only some rows are known (select all)", () => {
    const s = summarize([row("a.png")], 250_000);
    expect(s.count).toBe(250_000);
    expect(s.known).toBe(1);
  });

  it("summarizes many kinds", () => {
    const s = summarize([row("a.a"), row("b.b"), row("c.c"), row("d.d"), row("e.e")], 5);
    expect(kindsText(s.kinds)).toBe("1 A file, 1 B file, 1 C file and 2 other kinds");
    expect(kindsText([])).toBe("");
  });
});
