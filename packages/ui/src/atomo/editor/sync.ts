// Keeping a controlled editor in step with its owner without fighting the
// user. The editor owns the document while the user types; it reports changes
// (possibly debounced, possibly across a sandbox boundary) and the owner
// usually feeds them straight back as `value`. Such an echo can arrive after
// the user typed more, so applying it would undo keystrokes and move the
// cursor. A `value` is applied only when it is neither the current text nor
// something the editor itself reported; `revision` forces a replace.

const KEPT = 32;

export class DocumentSync {
  private reported: string[] = [];
  private revision: number | undefined;

  constructor(revision?: number) {
    this.revision = revision;
  }

  /** The editor told its owner about `text`. */
  report(text: string): void {
    this.reported.push(text);
    if (this.reported.length > KEPT) this.reported.splice(0, this.reported.length - KEPT);
  }

  /** Should an incoming `value` replace the editor's `current` text? */
  accept(value: string, current: string, revision?: number): boolean {
    if (revision !== undefined && revision !== this.revision) {
      this.revision = revision;
      this.reported = [];
      return value !== current;
    }
    if (value === current) {
      this.reported = [];
      return false;
    }
    const echo = this.reported.lastIndexOf(value);
    if (echo >= 0) {
      // Older reports can no longer come back once a newer one has.
      this.reported.splice(0, echo + 1);
      return false;
    }
    this.reported = [];
    return true;
  }
}

/** Calls `fn` with the latest value after `delay` ms of quiet; `flush` runs a pending call now. */
export function debounced<T>(fn: (value: T) => void, delay: number): { call(value: T): void; flush(): void; cancel(): void } {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let pending: { value: T } | null = null;
  const run = () => {
    if (timer !== null) clearTimeout(timer);
    timer = null;
    const p = pending;
    pending = null;
    if (p) fn(p.value);
  };
  return {
    call(value) {
      pending = { value };
      if (delay <= 0) return run();
      if (timer !== null) clearTimeout(timer);
      timer = setTimeout(run, delay);
    },
    flush: run,
    cancel() {
      if (timer !== null) clearTimeout(timer);
      timer = null;
      pending = null;
    },
  };
}

export interface CheckedEdit {
  from: number;
  to: number;
  insert: string;
  anchor: number;
  head: number;
}

/** `edit` as a change to `doc`, or null if it does not fit (out of range, or `expect` no longer matches). */
export function checkEdit(doc: string, edit: { from: number; to: number; insert: string; expect?: string; anchor?: number; head?: number }): CheckedEdit | null {
  const { from, to, insert } = edit;
  if (!Number.isInteger(from) || !Number.isInteger(to) || from < 0 || to < from || to > doc.length) return null;
  if (edit.expect !== undefined && doc.slice(from, to) !== edit.expect) return null;
  const length = doc.length - (to - from) + insert.length;
  const at = (v: number | undefined, fallback: number) => (v !== undefined && Number.isInteger(v) && v >= 0 && v <= length ? v : fallback);
  const head = at(edit.head, from + insert.length);
  return { from, to, insert, anchor: at(edit.anchor, head), head };
}
