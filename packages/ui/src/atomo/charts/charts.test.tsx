import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { Sunburst } from "./Sunburst";
import { Treemap } from "./Treemap";
import type { ChartNode } from "./hierarchy";

const tree: ChartNode = {
  id: "root",
  label: "Home",
  value: 1000,
  children: [
    { id: "docs", label: "Documents", value: 600, children: [{ id: "a", label: "<script>alert(1)</script>", value: 400 }, { id: "b", label: "b.txt", value: 200 }] },
    { id: "pics", label: "Pictures", value: 400, color: "var(--color-image)" },
  ],
};

describe.each([
  ["Treemap", Treemap],
  ["Sunburst", Sunburst],
] as const)("%s", (_, Chart) => {
  it("renders an accessible svg with shapes and text-only labels", () => {
    const html = renderToStaticMarkup(<Chart root={tree} aria-label="Disk usage" valueFormat="bytes" selectedId="docs" />);
    expect(html).toContain("<svg");
    expect(html).toContain('aria-label="Disk usage"');
    expect(html).toContain('tabindex="0"');
    expect(html).toMatch(/data-id="docs"/);
    expect(html).toMatch(/data-id="pics"/);
    expect(html).toContain("var(--color-image)");
    expect(html).not.toMatch(/<script|foreignObject|<div[^>]*><b>/);
    expect(html).toContain("Home: 1.0 KB");
  });

  it("shows the focus when one is given", () => {
    const html = renderToStaticMarkup(<Chart root={tree} focusId="docs" aria-label="Usage" />);
    expect(html).not.toMatch(/data-id="pics"/);
    expect(html).toMatch(/data-id="a"/);
    expect(html).toContain("Documents: 600");
  });
});

it("Treemap labels cells and offers a way back out when zoomed", () => {
  const html = renderToStaticMarkup(<Treemap root={tree} focusId="docs" aria-label="Usage" />);
  expect(html).toContain("data-zoom-out");
  expect(html).toContain("b.txt");
  expect(html).toContain("&lt;script&gt;");
});
