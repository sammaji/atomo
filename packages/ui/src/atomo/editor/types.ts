export type CodeLanguage = "plain" | "markdown";

/** Offsets into the document (UTF-16 code units, as in JavaScript strings). */
export interface EditorSelection {
  anchor: number;
  head: number;
}

/**
 * One change for the editor to make itself, so it keeps the cursor, focus and
 * undo history (a formatting button, an inserted snippet). Applied once per
 * new `id`; the result is reported through `onChange` like typing.
 */
export interface EditorEdit {
  id: number;
  from: number;
  to: number;
  insert: string;
  /**
   * Apply only if the text between `from` and `to` is exactly this. An edit
   * computed from a text the user has typed past since is dropped instead of
   * landing in the wrong place.
   */
  expect?: string;
  /** Selection afterwards, in the new document; default: the cursor after `insert`. */
  anchor?: number;
  head?: number;
}

export interface CodeEditorProps {
  /**
   * The document. Applied when it differs from the editor's text and is not a
   * change the editor reported itself (echoes of `onChange` are ignored, so
   * feeding `onChange` back into `value` never moves the cursor).
   */
  value: string;
  /** The text after the user changed it (debounced by `changeDelay`). */
  onChange?(value: string): void;
  /** Milliseconds of quiet before `onChange` (default 0). Pending changes flush on blur, save and unmount. */
  changeDelay?: number;
  /** ⌘S / Ctrl+S with the current text. */
  onSave?(value: string): void;
  language?: CodeLanguage;
  readOnly?: boolean;
  /** Default true. */
  lineNumbers?: boolean;
  /** Soft-wrap long lines (default false). */
  wrap?: boolean;
  /** Bump to replace the document with `value` even if it matches something the editor reported. */
  revision?: number;
  /** The selection, reported like `onChange` (after it, and after `changeDelay` ms of quiet). */
  onSelectionChange?(selection: EditorSelection): void;
  /** A change to apply to the current text (ignored while `readOnly`). */
  edit?: EditorEdit;
  "aria-label": string;
  className?: string;
}
