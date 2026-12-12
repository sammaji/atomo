import { describe, expect, it } from "vitest";
import { decodesNatively, MAX_WHOLE_BYTES } from "./formats";

describe("decodesNatively", () => {
  it("shows common formats directly everywhere", () => {
    for (const p of ["macos", "windows", "linux"]) {
      expect(decodesNatively("a.JPG", 10, p)).toBe(true);
      expect(decodesNatively("icon.svg", 10, p)).toBe(true);
    }
  });

  it("uses the thumbnail for formats the engine can't decode", () => {
    expect(decodesNatively("a.heic", 10, "macos")).toBe(true);
    expect(decodesNatively("a.heic", 10, "windows")).toBe(false);
    expect(decodesNatively("a.tiff", 10, "linux")).toBe(false);
    expect(decodesNatively("a.avif", 10, "linux")).toBe(false);
    expect(decodesNatively("raw.CR3", 10, "macos")).toBe(false);
    expect(decodesNatively("art.psd", 10, "macos")).toBe(false);
  });

  it("uses the thumbnail beyond what the capability URL serves whole", () => {
    expect(decodesNatively("big.png", MAX_WHOLE_BYTES + 1, "macos")).toBe(false);
  });
});
