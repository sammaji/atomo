import { describe, expect, it } from "vitest";
import { classifyLink } from "./links";

const DOC = "file:///Users/me/notes/plan.md";

describe("classifyLink", () => {
  it("recognises web addresses and in-document headings", () => {
    expect(classifyLink("https://example.com/a?b#c", DOC)).toEqual({ kind: "web", url: "https://example.com/a?b#c" });
    expect(classifyLink(" mailto:me@example.com", DOC)).toEqual({ kind: "web", url: "mailto:me@example.com" });
    expect(classifyLink("#next-steps", DOC)).toEqual({ kind: "heading", fragment: "next-steps" });
  });

  it("resolves relative Markdown files next to the document", () => {
    expect(classifyLink("ideas.md", DOC)).toEqual({ kind: "markdown", uri: "file:///Users/me/notes/ideas.md", name: "ideas.md" });
    expect(classifyLink("./sub/Read Me.markdown#intro", DOC)).toEqual({ kind: "markdown", uri: "file:///Users/me/notes/sub/Read%20Me.markdown", name: "Read Me.markdown" });
    expect(classifyLink("../todo%20list.md", DOC)).toMatchObject({ kind: "markdown", uri: "file:///Users/me/todo%20list.md", name: "todo list.md" });
  });

  it("resolves other files and folders", () => {
    expect(classifyLink("img/chart.png", DOC)).toEqual({ kind: "file", uri: "file:///Users/me/notes/img/chart.png", name: "chart.png", folder: false });
    expect(classifyLink("archive/", DOC)).toMatchObject({ kind: "file", uri: "file:///Users/me/notes/archive/", folder: true });
  });

  it("resolves root-relative paths and never climbs above the root", () => {
    expect(classifyLink("/etc/hosts", DOC)).toMatchObject({ kind: "file", uri: "file:///etc/hosts" });
    expect(classifyLink("../../../../../x.md", DOC)).toMatchObject({ kind: "markdown", uri: "file:///x.md" });
  });

  it("refuses other schemes", () => {
    for (const href of ["ftp://host/x", "file:///etc/passwd", "javascript:alert(1)", "//evil.example/x", ""]) {
      expect(classifyLink(href, DOC).kind).toBe("unsupported");
    }
  });

  it("works inside archives", () => {
    expect(classifyLink("other.md", "zip:file:///a/b.zip!/docs/x.md")).toMatchObject({ kind: "markdown", name: "other.md" });
  });
});
