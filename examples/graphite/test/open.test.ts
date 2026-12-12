import { describe, expect, it } from "vitest";
import { resolveOpenTarget, type EntryKind } from "../src/open";

const folder = async (): Promise<EntryKind> => ({ kind: "directory" });
const file = async (): Promise<EntryKind> => ({ kind: "file" });

describe("resolveOpenTarget", () => {
  it("opens the one folder it received (selected, or the one you are in)", async () => {
    expect(await resolveOpenTarget(["file:///repo/"], folder)).toEqual({ ok: true, folder: "file:///repo/" });
    expect(await resolveOpenTarget(["file:///link"], async () => ({ kind: "symlink", linkToDir: true }))).toEqual({ ok: true, folder: "file:///link" });
  });

  it("explains what is wrong instead of opening", async () => {
    expect(await resolveOpenTarget([], folder)).toMatchObject({ ok: false, message: "Open a folder first." });
    expect(await resolveOpenTarget(["file:///a/", "file:///b/"], folder)).toMatchObject({ ok: false });
    expect(await resolveOpenTarget(["gdrive:///My%20Drive/"], folder)).toMatchObject({ ok: false, message: "Graphite works on local folders only." });
    expect(await resolveOpenTarget(["file:///repo/notes.md"], file)).toMatchObject({ ok: false });
  });

  it("leaves a folder it can't inspect to the tab, which reports the problem", async () => {
    const failing = async (): Promise<EntryKind> => {
      throw new Error("not_found");
    };
    expect(await resolveOpenTarget(["file:///gone/"], failing)).toEqual({ ok: true, folder: "file:///gone/" });
  });
});
