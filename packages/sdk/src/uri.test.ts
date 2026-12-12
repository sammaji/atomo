import { describe, expect, it } from "vitest";
import { basename, breadcrumbs, childUri, displayUri, isHierarchical, parentUri, parseLocationInput, splitContainer } from "./uri";

describe("uri helpers", () => {
  it("joins children with encoding", () => {
    expect(childUri("file:///Users/me/", "a b#c", true)).toBe("file:///Users/me/a%20b%23c/");
    expect(childUri("file:///Users/me", "x", true)).toBe("file:///Users/me/x/");
    expect(childUri("file:///a/", "f.txt")).toBe("file:///a/f.txt");
    expect(childUri("synthetic:?count=5", "x", true)).toBeNull();
  });

  it("finds parents and stops at roots", () => {
    expect(parentUri("file:///Users/me/")).toBe("file:///Users/");
    expect(parentUri("file:///Users/me")).toBe("file:///Users/");
    expect(parentUri("file:///")).toBeNull();
    expect(parentUri("file:///C:/")).toBeNull();
    expect(parentUri("synthetic:?count=1")).toBeNull();
  });

  it("displays local paths decoded", () => {
    expect(displayUri("file:///Users/me/a%20b/")).toBe("/Users/me/a b/");
    expect(displayUri("synthetic:?count=1")).toBe("synthetic:?count=1");
  });

  it("parses typed locations", () => {
    expect(parseLocationInput("/tmp/a b", "file:///Users/me/")).toBe("file:///tmp/a%20b");
    expect(parseLocationInput("~/Documents", "file:///Users/me/")).toBe("file:///Users/me/Documents");
    expect(parseLocationInput("synthetic:?count=10", "file:///Users/me/")).toBe("synthetic:?count=10");
    expect(parseLocationInput("  ", "file:///")).toBeNull();
  });

  it("splits breadcrumbs", () => {
    expect(breadcrumbs("file:///Users/me/").map((c) => c.label)).toEqual(["/", "Users", "me"]);
    expect(breadcrumbs("file:///Users/me/")[2]!.uri).toBe("file:///Users/me/");
    expect(breadcrumbs("synthetic:?count=1")).toHaveLength(1);
  });

  it("navigates inside containers (zip:outer!/inner)", () => {
    const root = "zip:file:///a/b.zip!/";
    expect(splitContainer(root)).toEqual({ scheme: "zip", outer: "file:///a/b.zip", inner: "/" });
    expect(splitContainer("file:///a/b!/c")).toBeNull();
    expect(isHierarchical(root)).toBe(true);
    expect(childUri(root, "docs", true)).toBe("zip:file:///a/b.zip!/docs/");
    expect(childUri("zip:file:///a/b.zip!/docs", "a b!.md")).toBe("zip:file:///a/b.zip!/docs/a%20b%21.md");
    expect(parentUri("zip:file:///a/b.zip!/docs/x.md")).toBe("zip:file:///a/b.zip!/docs/");
    expect(parentUri("zip:file:///a/b.zip!/docs")).toBe(root);
    // Up from the container root lands in the folder holding the archive.
    expect(parentUri(root)).toBe("file:///a/");
    expect(basename(root)).toBe("b.zip");
    expect(basename("zip:file:///a/b.zip!/docs/caf%C3%A9")).toBe("café");
  });

  it("nests containers", () => {
    const nested = "zip:zip:file:///a.zip!/inner.zip!/x";
    expect(splitContainer(nested)).toEqual({ scheme: "zip", outer: "zip:file:///a.zip!/inner.zip", inner: "/x" });
    expect(parentUri("zip:zip:file:///a.zip!/inner.zip!/")).toBe("zip:file:///a.zip!/");
    expect(breadcrumbs(nested)).toEqual([
      { label: "/", uri: "file:///" },
      { label: "a.zip", uri: "zip:file:///a.zip!/" },
      { label: "inner.zip", uri: "zip:zip:file:///a.zip!/inner.zip!/" },
      { label: "x", uri: "zip:zip:file:///a.zip!/inner.zip!/x/" },
    ]);
  });

  it("shows the archive as a folder crumb", () => {
    expect(breadcrumbs("zip:file:///Users/x/a.zip!/docs/sub")).toEqual([
      { label: "/", uri: "file:///" },
      { label: "Users", uri: "file:///Users/" },
      { label: "x", uri: "file:///Users/x/" },
      { label: "a.zip", uri: "zip:file:///Users/x/a.zip!/" },
      { label: "docs", uri: "zip:file:///Users/x/a.zip!/docs/" },
      { label: "sub", uri: "zip:file:///Users/x/a.zip!/docs/sub/" },
    ]);
  });
});
