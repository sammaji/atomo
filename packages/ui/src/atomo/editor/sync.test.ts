import { describe, expect, it, vi } from "vitest";
import { DocumentSync, checkEdit, debounced } from "./sync";

describe("DocumentSync", () => {
  it("ignores echoes of reported changes, even late ones, and applies real replacements", () => {
    const sync = new DocumentSync();
    sync.report("a");
    sync.report("ab");
    // The user typed on to "abc" while the owner echoed "a", then "ab".
    expect(sync.accept("a", "abc")).toBe(false);
    expect(sync.accept("ab", "abc")).toBe(false);
    // An older report cannot come back after a newer one did.
    expect(sync.accept("a", "abc")).toBe(true);
    expect(sync.accept("abc", "abc")).toBe(false);
    expect(sync.accept("loaded from disk", "abc")).toBe(true);
  });

  it("replaces on a new revision even when the text matches an earlier report", () => {
    const sync = new DocumentSync(1);
    sync.report("draft");
    expect(sync.accept("draft", "draft!", 1)).toBe(false);
    expect(sync.accept("draft", "draft!", 2)).toBe(true);
    expect(sync.accept("draft", "draft", 2)).toBe(false);
  });
});

describe("debounced", () => {
  it("delivers the latest value after quiet, and on flush", () => {
    vi.useFakeTimers();
    const fn = vi.fn();
    const d = debounced(fn, 100);
    d.call("a");
    d.call("ab");
    vi.advanceTimersByTime(99);
    expect(fn).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(fn).toHaveBeenCalledExactlyOnceWith("ab");
    d.call("abc");
    d.flush();
    expect(fn).toHaveBeenLastCalledWith("abc");
    d.call("x");
    d.cancel();
    vi.advanceTimersByTime(200);
    expect(fn).toHaveBeenCalledTimes(2);
    vi.useRealTimers();
  });
});

describe("checkEdit", () => {
  it("places the cursor after the insert unless a selection is given", () => {
    expect(checkEdit("hello", { from: 0, to: 5, insert: "**hello**" })).toEqual({ from: 0, to: 5, insert: "**hello**", anchor: 9, head: 9 });
    expect(checkEdit("hello", { from: 0, to: 5, insert: "**hello**", anchor: 2, head: 7 })).toMatchObject({ anchor: 2, head: 7 });
  });

  it("drops edits that do not fit the current text", () => {
    expect(checkEdit("hello", { from: 2, to: 9, insert: "x" })).toBeNull();
    expect(checkEdit("hello", { from: 3, to: 1, insert: "x" })).toBeNull();
    expect(checkEdit("hello", { from: 0.5, to: 1, insert: "x" })).toBeNull();
    expect(checkEdit("hello", { from: 0, to: 5, insert: "x", expect: "help!" })).toBeNull();
    expect(checkEdit("hello", { from: 0, to: 4, insert: "x", expect: "hell" })).not.toBeNull();
  });

  it("falls back to the default cursor for a selection outside the new text", () => {
    expect(checkEdit("ab", { from: 0, to: 2, insert: "c", anchor: 0, head: 5 })).toMatchObject({ anchor: 0, head: 1 });
  });
});
