import { describe, expect, it } from "vitest";
import type { PreviewerMatch } from "@atomo/sdk";
import { choosePreviewer, step } from "./select";

const m = (id: string, over: Partial<PreviewerMatch> = {}): PreviewerMatch => ({
  id,
  title: id,
  plugin: id,
  render: "in-realm",
  surfaces: ["pane", "quicklook", "tab"],
  priority: "default",
  streaming: false,
  tooLarge: false,
  isDefault: false,
  associated: false,
  specificity: "extension",
  ...over,
});
const all = () => true;

describe("choosePreviewer", () => {
  it("takes the kernel's winner", () => {
    const c = choosePreviewer([m("md"), m("text")], "quicklook", all);
    expect(c).toMatchObject({ kind: "render", match: { id: "md" } });
    expect(c.kind === "render" && c.alternatives.map((a) => a.id)).toEqual(["md", "text"]);
  });

  it("honours the user's pick from Preview with…, and ignores an unknown one", () => {
    expect(choosePreviewer([m("md"), m("text")], "pane", all, "text")).toMatchObject({ match: { id: "text" } });
    expect(choosePreviewer([m("md"), m("text")], "pane", all, "gone")).toMatchObject({ match: { id: "md" } });
  });

  it("skips previewers without the surface, without a component, or needing a sandbox runtime", () => {
    const matches = [m("a", { surfaces: ["tab"] }), m("b", { render: "sandbox" }), m("c"), m("d")];
    expect(choosePreviewer(matches, "pane", (id) => id !== "c")).toMatchObject({ kind: "render", match: { id: "d" } });
  });

  it("falls through to a previewer that fits before showing the too-large fallback", () => {
    expect(choosePreviewer([m("pdf", { tooLarge: true, maxSize: 10 }), m("hex", { streaming: true })], "pane", all)).toMatchObject({ kind: "render", match: { id: "hex" } });
    const c = choosePreviewer([m("pdf", { tooLarge: true, maxSize: 10 })], "pane", all);
    expect(c).toMatchObject({ kind: "tooLarge", match: { id: "pdf" } });
    // An explicit pick of a too-large previewer shows the fallback for it.
    expect(choosePreviewer([m("pdf", { tooLarge: true }), m("hex")], "pane", all, "pdf")).toMatchObject({ kind: "tooLarge" });
  });

  it("reports none when nothing applies", () => {
    expect(choosePreviewer([], "pane", all)).toEqual({ kind: "none", alternatives: [] });
    expect(choosePreviewer([m("a")], "pane", () => false)).toEqual({ kind: "none", alternatives: [] });
  });

  it("never picks an option previewer by default, but offers it", () => {
    const hex = m("hex", { priority: "option", specificity: "catchAll" });
    expect(choosePreviewer([hex], "quicklook", all)).toEqual({ kind: "none", alternatives: [hex] });
    expect(choosePreviewer([m("text"), hex], "quicklook", all)).toMatchObject({ kind: "render", match: { id: "text" } });
    expect(choosePreviewer([hex], "quicklook", all, "hex")).toMatchObject({ kind: "render", match: { id: "hex" } });
    expect(choosePreviewer([{ ...hex, associated: true }], "quicklook", all)).toMatchObject({ kind: "render", match: { id: "hex" } });
  });
});

describe("step", () => {
  it("wraps around and refuses single items", () => {
    expect(step(0, 3, 1)).toBe(1);
    expect(step(2, 3, 1)).toBe(0);
    expect(step(0, 3, -1)).toBe(2);
    expect(step(0, 1, 1)).toBeNull();
  });
});
