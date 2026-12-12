// The open document: what is on disk, what is in the editor, and the save and
// conflict flow between them. A pure reducer plus the async steps that drive
// it through injected I/O, so all of it is testable without a host.

export interface Draft {
  text: string;
  /** Version of the file the draft was edited from. */
  baseVersion: string;
  savedAt: number;
}

export interface DocState {
  phase: "loading" | "ready" | "failed";
  error?: string;
  /** The editor's text, as last reported. */
  text: string;
  /** The text last loaded from or saved to disk. */
  base: string;
  /** The file's version matching `base` ("" when unknown). */
  version: string;
  /** Bumped when the editor must take `text` even if it reported it before (load, reload, restore). */
  revision: number;
  saving: boolean;
  /** The file changed on disk since it was loaded; saving needs a decision. */
  conflict: boolean;
  /** Unsaved changes from an earlier session that could not be restored silently. */
  draftOffer: Draft | null;
  /** The editor's text came from a draft rather than from disk. */
  restored: boolean;
}

export type DocEvent =
  | { type: "loaded"; text: string; version: string; draft?: Draft | null }
  | { type: "loadFailed"; message: string }
  | { type: "edited"; text: string }
  | { type: "saveStarted" }
  | { type: "saved"; text: string; version: string }
  | { type: "saveFailed" }
  | { type: "conflict" }
  | { type: "restoreDraft" }
  | { type: "discardDraft" };

export const initialDoc: DocState = {
  phase: "loading",
  text: "",
  base: "",
  version: "",
  revision: 0,
  saving: false,
  conflict: false,
  draftOffer: null,
  restored: false,
};

/** "0000000000000000" is how the VFS says it has no version for a file. */
export const knownVersion = (v: string | undefined): string => (v && !/^0+$/.test(v) ? v : "");

export function reduce(s: DocState, e: DocEvent): DocState {
  switch (e.type) {
    case "loaded": {
      const loaded: DocState = {
        ...initialDoc,
        phase: "ready",
        text: e.text,
        base: e.text,
        version: knownVersion(e.version),
        revision: s.revision + 1,
      };
      const draft = e.draft;
      if (!draft || draft.text === e.text) return loaded;
      // Edited from the very file on disk: nothing was lost in between, take it back as it was.
      if (draft.baseVersion !== "" && draft.baseVersion === loaded.version) return { ...loaded, text: draft.text, restored: true };
      return { ...loaded, draftOffer: draft };
    }
    case "loadFailed":
      return { ...s, phase: "failed", error: e.message, saving: false };
    case "edited":
      return s.phase === "ready" ? { ...s, text: e.text } : s;
    case "saveStarted":
      return { ...s, saving: true };
    case "saved":
      return { ...s, saving: false, conflict: false, restored: false, base: e.text, version: knownVersion(e.version) };
    case "saveFailed":
      return { ...s, saving: false };
    case "conflict":
      return { ...s, saving: false, conflict: true };
    case "restoreDraft":
      return s.draftOffer ? { ...s, text: s.draftOffer.text, draftOffer: null, restored: true, revision: s.revision + 1 } : s;
    case "discardDraft":
      return s.restored ? { ...s, text: s.base, restored: false, draftOffer: null, revision: s.revision + 1 } : { ...s, draftOffer: null };
  }
}

export const isDirty = (s: DocState): boolean => s.phase === "ready" && s.text !== s.base;

/** What to keep in storage for this state: the unsaved text, or nothing. */
export function draftOf(s: DocState, now: number): Draft | null {
  return isDirty(s) ? { text: s.text, baseVersion: s.version, savedAt: now } : null;
}

export function isDraft(v: unknown): v is Draft {
  if (!v || typeof v !== "object") return false;
  const d = v as Record<string, unknown>;
  return typeof d.text === "string" && typeof d.baseVersion === "string" && typeof d.savedAt === "number";
}

export const draftKey = (uri: string): string => `draft:${uri}`;

export function tabTitle(name: string, dirty: boolean): string {
  return dirty ? `● ${name}` : name;
}

// ---------------------------------------------------------------------------
// Saving

export type ConflictChoice = "reload" | "overwrite" | "keep";

export interface DocIo {
  read(): Promise<{ text: string; version: string }>;
  /** Rejects with an error whose `code` is `conflict` when `expectVersion` is stale. */
  write(text: string, expectVersion: string | undefined): Promise<{ version: string }>;
  /** The file's current version, or undefined if it no longer exists. */
  currentVersion(): Promise<string | undefined>;
  chooseOnConflict(): Promise<ConflictChoice>;
  reportError(message: string): void;
}

export interface Doc {
  get(): DocState;
  dispatch(e: DocEvent): void;
}

export type SaveOutcome = "saved" | "skipped" | "failed" | "conflict" | "reloaded";

const codeOf = (e: unknown) => (e && typeof e === "object" && "code" in e ? String((e as { code: unknown }).code) : undefined);
const messageOf = (e: unknown) => (e instanceof Error ? e.message : String(e));

async function write(io: DocIo, doc: Doc, expectVersion: string | undefined): Promise<SaveOutcome> {
  const text = doc.get().text;
  doc.dispatch({ type: "saveStarted" });
  try {
    const entry = await io.write(text, expectVersion || undefined);
    doc.dispatch({ type: "saved", text, version: entry.version });
    return "saved";
  } catch (e) {
    if (codeOf(e) === "conflict") {
      doc.dispatch({ type: "conflict" });
      return "conflict";
    }
    doc.dispatch({ type: "saveFailed" });
    io.reportError(messageOf(e));
    return "failed";
  }
}

/**
 * Save the editor's text if the file is still the version it was loaded
 * from. When it changed on disk, ask: reload (discard the edits), overwrite,
 * or keep editing (the conflict stays flagged and the next save asks again).
 * `interactive: false` (autosave) never asks: it leaves the conflict flagged.
 */
export async function save(io: DocIo, doc: Doc, { interactive = true } = {}): Promise<SaveOutcome> {
  const s = doc.get();
  if (s.phase !== "ready" || s.saving || (!s.conflict && !isDirty(s))) return "skipped";
  if (s.conflict) return interactive ? resolveConflict(io, doc) : "skipped";
  const outcome = await write(io, doc, s.version);
  return outcome === "conflict" && interactive ? resolveConflict(io, doc) : outcome;
}

export async function resolveConflict(io: DocIo, doc: Doc): Promise<SaveOutcome> {
  const choice = await io.chooseOnConflict();
  if (choice === "keep") return "conflict";
  if (choice === "reload") return reload(io, doc);
  let version: string | undefined;
  try {
    version = await io.currentVersion();
  } catch (e) {
    io.reportError(messageOf(e));
    return "failed";
  }
  // Overwriting a file that was deleted meanwhile creates it again.
  return write(io, doc, version);
}

export async function reload(io: DocIo, doc: Doc): Promise<SaveOutcome> {
  try {
    const file = await io.read();
    doc.dispatch({ type: "loaded", text: file.text, version: file.version });
    return "reloaded";
  } catch (e) {
    io.reportError(messageOf(e));
    return "failed";
  }
}
