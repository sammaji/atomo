import { describe, expect, it } from "vitest";
import { formatChange, type FormatKind, type TextChange } from "./format";

// Selections are written « » (a cursor |) so Markdown's own brackets stay text.

/** Apply a change the way the editor does and mark the resulting selection. */
function apply(text: string, c: TextChange): string {
  expect(text.slice(c.from, c.to)).toBe(c.expect);
  const out = text.slice(0, c.from) + c.insert + text.slice(c.to);
  const [a, b] = [Math.min(c.anchor, c.head), Math.max(c.anchor, c.head)];
  return a === b ? `${out.slice(0, a)}|${out.slice(a)}` : `${out.slice(0, a)}«${out.slice(a, b)}»${out.slice(b)}`;
}

function format(marked: string, kind: FormatKind): string {
  const cursor = marked.indexOf("|");
  const text = marked.replace(/[«»|]/g, "");
  const anchor = cursor >= 0 ? cursor : marked.indexOf("«");
  const head = cursor >= 0 ? cursor : marked.indexOf("»") - 1;
  return apply(text, formatChange(text, { anchor, head }, kind));
}

describe("inline formats", () => {
  it("wraps the selection and keeps it selected", () => {
    expect(format("say «hello» now", "bold")).toBe("say **«hello»** now");
    expect(format("say «hello» now", "italic")).toBe("say _«hello»_ now");
    expect(format("run «ls -l» now", "code")).toBe("run `«ls -l»` now");
  });

  it("inserts a selected placeholder at a cursor", () => {
    expect(format("a | b", "bold")).toBe("a **«bold text»** b");
    expect(format("|", "code")).toBe("`«code»`");
  });

  it("removes the format when applied again, selected inside or with the markers", () => {
    expect(format("say **«hello»** now", "bold")).toBe("say «hello» now");
    expect(format("say «**hello**» now", "bold")).toBe("say «hello» now");
    expect(format("say _«hi»_", "italic")).toBe("say «hi»");
  });

  it("keeps surrounding spaces outside the markers", () => {
    expect(format("a« word »b", "bold")).toBe("a **«word»** b");
  });

  it("italic inside bold adds underscores instead of eating a star", () => {
    expect(format("**«x»**", "italic")).toBe("**_«x»_**");
  });

  it("fences a multi-line selection as a code block, and unfences it", () => {
    expect(format("x\n«let a = 1;\nlet b = 2;»\ny", "code")).toBe("x\n```\n«let a = 1;\nlet b = 2;»\n```\ny");
    expect(format("«```\nlet a;\n```»", "code")).toBe("«let a;»");
  });

  it("clamps a stale selection to the text", () => {
    const c = formatChange("ab", { anchor: 10, head: 40 }, "bold");
    expect(c.from).toBe(2);
    expect(c.to).toBe(2);
  });
});

describe("line formats", () => {
  it("toggles list items on every selected line, skipping blank ones", () => {
    expect(format("«one\n\ntwo»", "list")).toBe("«- one\n\n- two»");
    expect(format("«- one\n\n* two»", "list")).toBe("«one\n\ntwo»");
    expect(format("«  nested»", "list")).toBe("«  - nested»");
  });

  it("adds the marker to the lines that lack it when some have it", () => {
    expect(format("«- one\ntwo»", "list")).toBe("«- - one\n- two»");
  });

  it("keeps a cursor where it was in the text", () => {
    expect(format("hel|lo", "list")).toBe("- hel|lo");
    expect(format("- hel|lo", "list")).toBe("hel|lo");
    expect(format("hel|lo", "quote")).toBe("> hel|lo");
    expect(format("|", "quote")).toBe("> |");
  });

  it("quotes blank lines inside a multi-line quote so it stays one quote", () => {
    expect(format("«a\n\nb»", "quote")).toBe("«> a\n>\n> b»");
    expect(format("«> a\n>\n> b»", "quote")).toBe("«a\n\nb»");
  });

  it("works on the whole line from anywhere in it", () => {
    expect(format("first\nse«co»nd\nthird", "quote")).toBe("first\n«> second»\nthird");
  });

  it("leaves out a line the selection only reaches the start of", () => {
    expect(format("«a\n»b", "list")).toBe("«- a»\nb");
  });

  it("cycles headings: none, #, ##, ###, none", () => {
    expect(format("Ti|tle", "heading")).toBe("# Ti|tle");
    expect(format("# Ti|tle", "heading")).toBe("## Ti|tle");
    expect(format("## Ti|tle", "heading")).toBe("### Ti|tle");
    expect(format("### Ti|tle", "heading")).toBe("Ti|tle");
    expect(format("|# Title", "heading")).toBe("## |Title");
  });
});

describe("links", () => {
  it("turns selected text into a link and selects the address to type", () => {
    expect(format("see «docs» here", "link")).toBe("see [docs](«https://») here");
  });

  it("uses a selected address as the target", () => {
    expect(format("«https://example.com»", "link")).toBe("[«link text»](https://example.com)");
  });

  it("inserts a template at a cursor", () => {
    expect(format("|", "link")).toBe("[«link text»](https://)");
  });

  it("unlinks a selected link", () => {
    expect(format('«[docs](https://x.org "t")»', "link")).toBe("«docs»");
  });
});
