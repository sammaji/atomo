import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { DiffView } from "./DiffView";

const DIFF = ["diff --git a/x.html b/x.html", "--- a/x.html", "+++ b/x.html", "@@ -1,2 +1,2 @@ <section>", " keep", "-<script>alert(1)</script>", '+<img src=x onerror="alert(2)">', ""].join("\n");

describe("DiffView", () => {
  it("renders unified diffs as text, never as markup", () => {
    const html = renderToStaticMarkup(<DiffView diff={DIFF} aria-label="Changes" />);
    expect(html).not.toMatch(/<script|<img/i);
    expect(html).toContain("&lt;script&gt;alert(1)&lt;/script&gt;");
    expect(html).toContain("&lt;img src=x");
    expect(html).toContain("x.html");
    expect(html).toContain("@@ -1,2 +1,2 @@");
    expect(html).toContain('data-line="1"');
  });

  it("renders side by side", () => {
    const html = renderToStaticMarkup(<DiffView diff={DIFF} mode="split" aria-label="Changes" />);
    expect(html).toContain("&lt;script&gt;");
    expect(html).toContain("table-fixed");
    // The deletion and the addition share a row.
    expect(html).toMatch(/<tr>(?:(?!<\/tr>).)*&lt;script&gt;(?:(?!<\/tr>).)*&lt;img/);
  });

  it("renders hunk action buttons with their labels", () => {
    const html = renderToStaticMarkup(
      <DiffView diff={DIFF} aria-label="Changes" hunkActions={[{ id: "stage", label: "Stage hunk" }, { id: "discard", label: "Discard" }]} onHunkAction={() => {}} />,
    );
    expect(html).toContain("Stage hunk");
    expect(html).toContain("Discard");
    expect(html.match(/<button/g)).toHaveLength(2);
  });

  it("shows the empty text without files, and summarises past the line cap", () => {
    expect(renderToStaticMarkup(<DiffView diff="" emptyText="Clean" aria-label="Changes" />)).toContain("Clean");
    const big = ["--- a/x", "+++ b/x", "@@ -1,3 +1,3 @@", " a", " b", " c", "@@ -10,2 +10,2 @@", " d", " e", ""].join("\n");
    const html = renderToStaticMarkup(<DiffView diff={big} maxLines={3} aria-label="Changes" />);
    expect(html).toContain("2 more lines not shown");
  });
});
