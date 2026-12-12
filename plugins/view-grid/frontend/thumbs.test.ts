import { describe, expect, it } from "vitest";
import type { ThumbResult } from "@atomo/sdk";
import { thumbKey, thumbnailFilter, thumbScale, ThumbStore } from "./thumbs";

function setup() {
  const requests: Array<{ uris: string[]; size: number; scale: number }> = [];
  const cancels: string[][] = [];
  const answers = new Map<string, ThumbResult["state"]>();
  const frames: Array<() => void> = [];
  const store = new ThumbStore(
    {
      request: async (uris, size, scale) => {
        requests.push({ uris, size, scale });
        return uris.map((uri) => {
          const state = answers.get(uri) ?? "pending";
          return { uri, size, scale, state, url: state === "ready" ? `atomo-thumb://localhost/${uri.length}` : undefined };
        });
      },
      cancel: (uris) => cancels.push(uris),
    },
    (fn) => frames.push(fn),
  );
  const frame = async () => {
    for (const f of frames.splice(0)) f();
    await Promise.resolve();
    await Promise.resolve();
  };
  return { store, requests, cancels, answers, frame };
}
const vis = (...uris: string[]) => uris.map((uri) => ({ uri, modified: 1 }));

describe("ThumbStore", () => {
  it("batches the visible items of a frame into one request", async () => {
    const t = setup();
    t.store.setVisible(vis("a", "b"), 96, 2);
    t.store.setVisible(vis("a", "b", "c"), 96, 2);
    expect(t.requests).toHaveLength(0);
    await t.frame();
    expect(t.requests).toEqual([{ uris: ["a", "b", "c"], size: 96, scale: 2 }]);
    // Nothing new: no request.
    t.store.setVisible(vis("a", "b", "c"), 96, 2);
    await t.frame();
    expect(t.requests).toHaveLength(1);
  });

  it("shows ready results at once and pending ones when the ready event arrives", async () => {
    const t = setup();
    t.answers.set("a", "ready");
    const seen: string[] = [];
    t.store.subscribe(thumbKey("b", 96, 1), () => seen.push("b"));
    t.store.setVisible(vis("a", "b"), 96, 1);
    await t.frame();
    expect(t.store.url(thumbKey("a", 96, 1))).toMatch(/^atomo-thumb:/);
    expect(t.store.url(thumbKey("b", 96, 1))).toBeNull();
    t.store.apply([{ uri: "b", size: 96, scale: 1, state: "ready", url: "atomo-thumb://localhost/k" }]);
    expect(t.store.url(thumbKey("b", 96, 1))).toBe("atomo-thumb://localhost/k");
    expect(seen).toEqual(["b"]);
  });

  it("cancels pending thumbnails that scrolled away, in one batch, and re-requests when they return", async () => {
    const t = setup();
    t.store.setVisible(vis("a", "b", "c"), 96, 1);
    await t.frame();
    t.store.setVisible(vis("c", "d"), 96, 1);
    await t.frame();
    expect(t.cancels).toEqual([["a", "b"]]);
    expect(t.requests.map((r) => r.uris)).toEqual([["a", "b", "c"], ["d"]]);
    // A late ready event for a cancelled item is ignored.
    t.store.apply([{ uri: "a", size: 96, scale: 1, state: "ready", url: "x" }]);
    expect(t.store.url(thumbKey("a", 96, 1))).toBeNull();
    t.store.setVisible(vis("a"), 96, 1);
    await t.frame();
    expect(t.requests.at(-1)!.uris).toEqual(["a"]);
  });

  it("drops queued items that leave before the frame without cancelling them", async () => {
    const t = setup();
    t.store.setVisible(vis("a", "b"), 96, 1);
    t.store.setVisible(vis("b"), 96, 1);
    await t.frame();
    expect(t.requests.map((r) => r.uris)).toEqual([["b"]]);
    expect(t.cancels).toEqual([]);
  });

  it("re-requests when the entry changed and keeps failures sticky", async () => {
    const t = setup();
    t.answers.set("a", "ready");
    t.store.setVisible(vis("a"), 96, 1);
    await t.frame();
    t.store.markFailed(thumbKey("a", 96, 1));
    expect(t.store.url(thumbKey("a", 96, 1))).toBeNull();
    t.store.setVisible(vis("a"), 96, 1);
    await t.frame();
    expect(t.requests).toHaveLength(1);
    t.store.setVisible([{ uri: "a", modified: 2 }], 96, 1);
    await t.frame();
    expect(t.requests).toHaveLength(2);
    expect(t.store.url(thumbKey("a", 96, 1))).toMatch(/^atomo-thumb:/);
  });

  it("keys by size bucket and scale", async () => {
    const t = setup();
    t.store.setVisible(vis("a"), 96, 1);
    await t.frame();
    t.store.setVisible(vis("a"), 160, 2);
    await t.frame();
    expect(t.requests.map((r) => [r.size, r.scale])).toEqual([
      [96, 1],
      [160, 2],
    ]);
  });
});

describe("thumbnailFilter", () => {
  it("asks only for names a generator can handle", () => {
    const f = thumbnailFilter([{ selector: { extensions: ["png", "cr3"] } }, { selector: { mimeTypes: ["video/*", "application/pdf"] } }]);
    expect(f("a.PNG")).toBe(true);
    expect(f("raw.cr3")).toBe(true);
    expect(f("clip.mov")).toBe(true);
    expect(f("doc.pdf")).toBe(true);
    expect(f("main.rs")).toBe(false);
  });

  it("a catch-all generator makes everything a candidate", () => {
    expect(thumbnailFilter([{ selector: {} }])("main.rs")).toBe(true);
  });

  it("clamps the scale", () => {
    expect(thumbScale(1.5)).toBe(2);
    expect(thumbScale(4)).toBe(3);
    expect(thumbScale(0)).toBe(1);
  });
});
