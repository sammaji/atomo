import { describe, expect, it, vi } from "vitest";
import { draftOf, initialDoc, isDirty, isDraft, reduce, save, tabTitle, type ConflictChoice, type Doc, type DocEvent, type DocIo, type DocState } from "./session";

const V1 = "00000000000000a1";
const V2 = "00000000000000b2";

function ready(text = "disk", version = V1): DocState {
  return reduce(initialDoc, { type: "loaded", text, version });
}

function makeDoc(state: DocState): Doc & { events: DocEvent["type"][] } {
  let s = state;
  const events: DocEvent["type"][] = [];
  return {
    events,
    get: () => s,
    dispatch: (e) => {
      events.push(e.type);
      s = reduce(s, e);
    },
  };
}

class ConflictError extends Error {
  readonly code = "conflict";
}

/** A file on a fake disk, whose version moves on every write. */
function fakeDisk(text: string, version: string, choices: ConflictChoice[] = []) {
  const disk = { text, version, writes: 0 };
  const io: DocIo & { errors: string[] } = {
    errors: [],
    read: async () => ({ text: disk.text, version: disk.version }),
    write: async (t, expectVersion) => {
      if (expectVersion !== undefined && expectVersion !== disk.version) throw new ConflictError("changed");
      disk.writes++;
      disk.text = t;
      disk.version = `v${disk.writes}`.padStart(16, "0");
      return { version: disk.version };
    },
    currentVersion: async () => disk.version,
    chooseOnConflict: vi.fn(async () => choices.shift() ?? "keep"),
    reportError: (m) => void io.errors.push(m),
  };
  return { disk, io };
}

describe("dirty tracking", () => {
  it("is dirty while the text differs from the file, and clean again after undoing back", () => {
    let s = ready("a");
    expect(isDirty(s)).toBe(false);
    s = reduce(s, { type: "edited", text: "ab" });
    expect(isDirty(s)).toBe(true);
    s = reduce(s, { type: "edited", text: "a" });
    expect(isDirty(s)).toBe(false);
  });

  it("stays dirty after a save if the user typed on meanwhile", () => {
    let s = reduce(ready("a"), { type: "edited", text: "ab" });
    s = reduce(s, { type: "saveStarted" });
    s = reduce(s, { type: "edited", text: "abc" });
    s = reduce(s, { type: "saved", text: "ab", version: V2 });
    expect(s).toMatchObject({ base: "ab", version: V2, saving: false });
    expect(isDirty(s)).toBe(true);
  });

  it("ignores edits before the file is loaded", () => {
    expect(reduce(initialDoc, { type: "edited", text: "x" })).toBe(initialDoc);
  });

  it("titles a dirty tab with a dot", () => {
    expect(tabTitle("a.md", true)).toBe("● a.md");
    expect(tabTitle("a.md", false)).toBe("a.md");
  });

  it("treats an all-zero version as unknown", () => {
    expect(ready("x", "0000000000000000").version).toBe("");
  });
});

describe("drafts", () => {
  it("keeps only unsaved text", () => {
    expect(draftOf(ready("a"), 1)).toBeNull();
    expect(draftOf(reduce(ready("a"), { type: "edited", text: "b" }), 5)).toEqual({ text: "b", baseVersion: V1, savedAt: 5 });
  });

  it("restores a draft silently when the file has not changed since", () => {
    const s = reduce(initialDoc, { type: "loaded", text: "a", version: V1, draft: { text: "a+", baseVersion: V1, savedAt: 1 } });
    expect(s).toMatchObject({ text: "a+", base: "a", restored: true, draftOffer: null });
    expect(isDirty(s)).toBe(true);
    const discarded = reduce(s, { type: "discardDraft" });
    expect(discarded).toMatchObject({ text: "a", restored: false, revision: s.revision + 1 });
  });

  it("offers a draft made from an older version of the file", () => {
    const draft = { text: "old+", baseVersion: V1, savedAt: 1 };
    let s = reduce(initialDoc, { type: "loaded", text: "new", version: V2, draft });
    expect(s).toMatchObject({ text: "new", draftOffer: draft, restored: false });
    s = reduce(s, { type: "restoreDraft" });
    expect(s).toMatchObject({ text: "old+", base: "new", draftOffer: null, restored: true });
  });

  it("drops a draft equal to the file", () => {
    expect(reduce(initialDoc, { type: "loaded", text: "a", version: V2, draft: { text: "a", baseVersion: V1, savedAt: 1 } }).draftOffer).toBeNull();
  });

  it("validates stored drafts", () => {
    expect(isDraft({ text: "a", baseVersion: "", savedAt: 1 })).toBe(true);
    expect(isDraft({ text: 1, baseVersion: "", savedAt: 1 })).toBe(false);
    expect(isDraft(null)).toBe(false);
  });
});

describe("saving", () => {
  it("writes with the loaded version and records the new one", async () => {
    const { disk, io } = fakeDisk("a", V1);
    const doc = makeDoc(reduce(ready("a"), { type: "edited", text: "ab" }));
    expect(await save(io, doc)).toBe("saved");
    expect(disk.text).toBe("ab");
    expect(doc.get()).toMatchObject({ base: "ab", version: disk.version, saving: false, conflict: false });
    expect(doc.events).toEqual(["saveStarted", "saved"]);
  });

  it("skips a clean document and a save already running", async () => {
    const { io } = fakeDisk("a", V1);
    expect(await save(io, makeDoc(ready("a")))).toBe("skipped");
    const busy = reduce(reduce(ready("a"), { type: "edited", text: "b" }), { type: "saveStarted" });
    expect(await save(io, makeDoc(busy))).toBe("skipped");
  });

  it("reports other failures and stays dirty", async () => {
    const { io } = fakeDisk("a", V1);
    io.write = async () => {
      throw Object.assign(new Error("disk full"), { code: "io" });
    };
    const doc = makeDoc(reduce(ready("a"), { type: "edited", text: "b" }));
    expect(await save(io, doc)).toBe("failed");
    expect(io.errors).toEqual(["disk full"]);
    expect(doc.get()).toMatchObject({ saving: false, conflict: false, text: "b" });
  });
});

describe("conflicts", () => {
  const changedOnDisk = (choices: ConflictChoice[]) => {
    const { disk, io } = fakeDisk("theirs", V2, choices);
    const doc = makeDoc(reduce(ready("mine-base", V1), { type: "edited", text: "mine" }));
    return { disk, io, doc };
  };

  it("reload discards the edits and shows the file as it is now", async () => {
    const { disk, io, doc } = changedOnDisk(["reload"]);
    expect(await save(io, doc)).toBe("reloaded");
    expect(disk.text).toBe("theirs");
    expect(doc.get()).toMatchObject({ text: "theirs", base: "theirs", version: V2, conflict: false });
    expect(isDirty(doc.get())).toBe(false);
  });

  it("overwrite writes over the current version", async () => {
    const { disk, io, doc } = changedOnDisk(["overwrite"]);
    expect(await save(io, doc)).toBe("saved");
    expect(disk.text).toBe("mine");
    expect(doc.get()).toMatchObject({ conflict: false, base: "mine" });
  });

  it("keep editing leaves the conflict flagged, and the next save asks again", async () => {
    const { disk, io, doc } = changedOnDisk(["keep", "overwrite"]);
    expect(await save(io, doc)).toBe("conflict");
    expect(doc.get()).toMatchObject({ conflict: true, saving: false, text: "mine" });
    expect(disk.text).toBe("theirs");
    expect(await save(io, doc)).toBe("saved");
    expect(io.chooseOnConflict).toHaveBeenCalledTimes(2);
    expect(disk.text).toBe("mine");
  });

  it("autosave never asks and never overwrites", async () => {
    const { disk, io, doc } = changedOnDisk(["overwrite"]);
    expect(await save(io, doc, { interactive: false })).toBe("conflict");
    expect(await save(io, doc, { interactive: false })).toBe("skipped");
    expect(io.chooseOnConflict).not.toHaveBeenCalled();
    expect(disk.text).toBe("theirs");
  });

  it("overwriting a file deleted meanwhile creates it again", async () => {
    const { disk, io, doc } = changedOnDisk(["overwrite"]);
    io.currentVersion = async () => undefined;
    const write = vi.spyOn(io, "write");
    expect(await save(io, doc)).toBe("saved");
    expect(write).toHaveBeenLastCalledWith("mine", undefined);
    expect(disk.text).toBe("mine");
  });

  it("a second conflict during overwrite stays flagged", async () => {
    const { io, doc } = changedOnDisk(["overwrite"]);
    io.currentVersion = async () => "stale-version-00";
    expect(await save(io, doc)).toBe("conflict");
    expect(doc.get().conflict).toBe(true);
  });
});
