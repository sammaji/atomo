import { describe, expect, it } from "vitest";
import { formatStats, textStats } from "./stats";

describe("textStats", () => {
  it("counts words, not Markdown markup", () => {
    expect(textStats("# Title\n\n- one *two*\n> three").words).toBe(4);
    expect(textStats("**bold** and `code` --- ***").words).toBe(3);
  });

  it("keeps contractions, hyphenated words and dotted names whole", () => {
    expect(textStats("don't well-known README.md 3.14").words).toBe(4);
  });

  it("counts each Chinese or Japanese character as a word", () => {
    expect(textStats("漢字 かな").words).toBe(4);
  });

  it("counts code points without line breaks, and lines", () => {
    expect(textStats("a😀\r\nb")).toEqual({ words: 2, characters: 3, lines: 2 });
    expect(textStats("")).toEqual({ words: 0, characters: 0, lines: 0 });
  });

  it("formats with singulars and thousands separators", () => {
    expect(formatStats({ words: 1, characters: 1234, lines: 1 })).toBe("1 word · 1,234 characters");
  });
});
