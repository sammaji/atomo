import { describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { Markdown } from "./Markdown";
import { isFollowableLink, parseInline, parseMarkdown } from "./parse";
import { renderBlocks } from "./render";

const html = (md: string, onLink: ((href: string) => void) | null = () => {}) => renderToStaticMarkup(<>{renderBlocks(parseMarkdown(md), { onLink: onLink ?? undefined })}</>);

describe("parseMarkdown", () => {
  it("parses headings, paragraphs, lists, code, quotes, rules and tables", () => {
    const blocks = parseMarkdown(
      "# Title\n\nSome *em* and **strong** and `code`.\n\n- a\n- b\n  - nested\n\n1. one\n2. two\n\n```rust\nfn main() {}\n```\n\n> quoted\n\n---\n\n| a | b |\n|:--|--:|\n| 1 | 2 |\n",
    );
    expect(blocks.map((b) => b.t)).toEqual(["h", "p", "list", "list", "code", "quote", "hr", "table"]);
    expect(blocks[4]).toEqual({ t: "code", lang: "rust", v: "fn main() {}" });
    const table = blocks[7] as Extract<(typeof blocks)[number], { t: "table" }>;
    expect(table.align).toEqual(["left", "right"]);
    const nested = blocks[2] as Extract<(typeof blocks)[number], { t: "list" }>;
    expect(nested.items[1]!.c.map((b) => b.t)).toEqual(["p", "list"]);
  });

  it("parses task lists and setext headings", () => {
    const [list, h] = parseMarkdown("- [x] done\n- [ ] todo\n\nHeading\n=======\n");
    expect(list).toMatchObject({ t: "list", items: [{ checked: true }, { checked: false }] });
    expect(h).toMatchObject({ t: "h", level: 1 });
  });

  it("keeps snake_case and escapes literal", () => {
    expect(parseInline("a snake_case_name and \\*not em\\*")).toEqual([{ t: "text", v: "a snake_case_name and *not em*" }]);
  });

  it("parses links, autolinks and images without resolving them", () => {
    expect(parseInline("[x](https://a.b/c) <https://d.e> ![alt](i.png)")).toEqual([
      { t: "link", href: "https://a.b/c", c: [{ t: "text", v: "x" }] },
      { t: "text", v: " " },
      { t: "link", href: "https://d.e", c: [{ t: "text", v: "https://d.e" }] },
      { t: "text", v: " " },
      { t: "image", alt: "alt", src: "i.png" },
    ]);
  });
});

describe("rendering is inert", () => {
  it("renders raw HTML, scripts and event handlers as text", () => {
    const out = html('<script>alert(1)</script>\n\n<img src=x onerror="alert(2)">\n\n<iframe src="https://evil"></iframe>');
    expect(out).not.toMatch(/<script|<img|<iframe/i);
    expect(out).toContain("&lt;script&gt;alert(1)&lt;/script&gt;");
    expect(out).toContain("&lt;img src=x onerror=");
  });

  it("never emits href or src, and makes javascript: links inert", () => {
    const onLink = vi.fn();
    const out = html("[click](javascript:alert(1)) [ok](https://example.com) ![p](https://tracker/pixel.png)", onLink);
    expect(out).not.toMatch(/href=|src=|<a |<img/i);
    expect(out).toContain('class="md-link inert"');
    expect(out).toContain("[p]");
  });

  it("reports relative links but never script-bearing ones", () => {
    expect(isFollowableLink("other.md")).toBe(true);
    expect(isFollowableLink("#top")).toBe(true);
    for (const bad of ["javascript:alert(1)", " java\tscript:alert(1)", "DATA:text/html,x", "vbscript:x", "file:///etc/passwd", ""]) expect(isFollowableLink(bad)).toBe(false);
    expect(html("[x](other.md)")).toContain('class="md-link"');
    expect(html("[x](other.md)", null)).toContain('class="md-link inert"');
  });

  it("renders a source string through the Markdown component", () => {
    const out = renderToStaticMarkup(<Markdown source={"# Hi\n\n<b>x</b>"} aria-label="Preview" compact />);
    expect(out).toContain("<h1>Hi</h1>");
    expect(out).toContain("&lt;b&gt;x&lt;/b&gt;");
    expect(out).toContain('aria-label="Preview"');
    expect(out).toContain("compact");
  });

  it("keeps code blocks as text", () => {
    expect(html("```html\n<b>bold</b>\n```")).toContain("&lt;b&gt;bold&lt;/b&gt;");
  });
});
