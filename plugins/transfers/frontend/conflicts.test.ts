import { describe, expect, it } from "vitest";
import type { OpConflict } from "@atomo/sdk";
import { choicesFor, current, decide, done, remaining, startSession, toResolutions } from "./conflicts";

const file = (name: string): OpConflict => ({ id: `file:///dst/${name}`, kind: "exists", target: `file:///dst/${name}`, allowed: ["ask", "skip", "replace", "keepBoth", "replaceIfNewer"] });
const dir = (name: string): OpConflict => ({ id: `file:///dst/${name}/`, kind: "exists", target: `file:///dst/${name}/`, allowed: ["ask", "skip", "replace", "keepBoth", "mergeFolders"] });

describe("conflict dialog → ops.apply resolutions", () => {
  it("offers the allowed policies, safest first, never `ask`", () => {
    expect(choicesFor(file("a"))).toEqual(["skip", "keepBoth", "replaceIfNewer", "replace"]);
    expect(choicesFor(dir("d"))).toEqual(["skip", "keepBoth", "mergeFolders", "replace"]);
  });

  it("maps one decision per conflict to byId", () => {
    let s = startSession([file("a"), file("b")]);
    expect(current(s)?.id).toBe("file:///dst/a");
    s = decide(s, "skip");
    expect(remaining(s)).toBe(1);
    s = decide(s, "replace");
    expect(done(s)).toBe(true);
    expect(toResolutions(s)).toEqual({ byId: { "file:///dst/a": "skip", "file:///dst/b": "replace" } });
  });

  it("applies to all remaining conflicts that allow the policy, with `all` as the fallback", () => {
    let s = startSession([file("a"), dir("d"), file("b")]);
    s = decide(s, "replaceIfNewer", true);
    // The folder doesn't allow replaceIfNewer: still asked.
    expect(current(s)?.id).toBe("file:///dst/d/");
    s = decide(s, "keepBoth");
    expect(toResolutions(s)).toEqual({
      byId: { "file:///dst/a": "replaceIfNewer", "file:///dst/b": "replaceIfNewer", "file:///dst/d/": "keepBoth" },
      all: "replaceIfNewer",
    });
  });

  it("merge-all doesn't become the fallback for files found inside the folders", () => {
    let s = startSession([dir("d"), dir("e")]);
    s = decide(s, "mergeFolders", true);
    expect(done(s)).toBe(true);
    expect(toResolutions(s)).toEqual({ byId: { "file:///dst/d/": "mergeFolders", "file:///dst/e/": "mergeFolders" } });
  });

  it("ignores decisions after the last conflict", () => {
    const s = decide(startSession([file("a")]), "skip");
    expect(decide(s, "replace")).toBe(s);
  });
});
