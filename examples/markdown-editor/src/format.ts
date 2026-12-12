// Formatting buttons as text changes. Each one turns the current text and
// selection into a single replacement (`from`..`to` → `insert`) plus the
// selection afterwards; the editor applies it itself (`CodeEditor`'s `edit`),
// so the cursor, focus and undo history behave as if the user had typed it.
// Applying a format to text that already has it removes it again.

export interface Selection {
  anchor: number;
  head: number;
}

export interface TextChange {
  from: number;
  to: number;
  insert: string;
  /** The text being replaced: the editor drops the change if it no longer matches. */
  expect: string;
  anchor: number;
  head: number;
}

export type FormatKind = "bold" | "italic" | "code" | "heading" | "list" | "quote" | "link";

export function formatChange(text: string, selection: Selection, kind: FormatKind): TextChange {
  const from = clamp(Math.min(selection.anchor, selection.head), text.length);
  const to = clamp(Math.max(selection.anchor, selection.head), text.length);
  switch (kind) {
    case "bold":
      return wrap(text, from, to, "**", "bold text");
    case "italic":
      return wrap(text, from, to, "_", "italic text");
    case "code":
      return text.slice(from, to).includes("\n") ? fence(text, from, to) : wrap(text, from, to, "`", "code");
    case "heading":
      return heading(text, from, to);
    case "list":
      return linePrefix(text, from, to, LIST_ITEM, "- ", false);
    case "quote":
      return linePrefix(text, from, to, QUOTE, "> ", true);
    case "link":
      return link(text, from, to);
  }
}

const clamp = (n: number, max: number) => (Number.isFinite(n) ? Math.max(0, Math.min(max, Math.trunc(n))) : 0);

function change(text: string, from: number, to: number, insert: string, anchor: number, head = anchor): TextChange {
  return { from, to, insert, expect: text.slice(from, to), anchor, head };
}

function wrap(text: string, from: number, to: number, marker: string, placeholder: string): TextChange {
  const n = marker.length;
  const inner = text.slice(from, to);
  if (from >= n && text.slice(from - n, from) === marker && text.slice(to, to + n) === marker) {
    return change(text, from - n, to + n, inner, from - n, to - n);
  }
  if (inner.length >= 2 * n + 1 && inner.startsWith(marker) && inner.endsWith(marker)) {
    const stripped = inner.slice(n, -n);
    return change(text, from, to, stripped, from, from + stripped.length);
  }
  // Markers must touch the words: `** bold **` is not bold, so surrounding spaces stay outside.
  const lead = /^\s*/.exec(inner)![0];
  const core = inner.slice(lead.length).trimEnd();
  const trail = inner.slice(lead.length + core.length);
  const body = core || placeholder;
  const start = from + lead.length + n;
  return change(text, from, to, `${lead}${marker}${body}${marker}${trail}`, start, start + body.length);
}

/** Whole lines touched by `from`..`to`; a selection ending at the start of a line leaves that line out. */
function lineRange(text: string, from: number, to: number): { start: number; end: number } {
  const start = text.lastIndexOf("\n", from - 1) + 1;
  const last = to > from && text[to - 1] === "\n" ? to - 1 : to;
  const nl = text.indexOf("\n", last);
  return { start, end: nl < 0 ? text.length : nl };
}

function fence(text: string, from: number, to: number): TextChange {
  const { start, end } = lineRange(text, from, to);
  const lines = text.slice(start, end).split("\n");
  if (lines.length >= 2 && /^\s*(```|~~~)/.test(lines[0]!) && /^\s*(```|~~~)\s*$/.test(lines[lines.length - 1]!)) {
    const body = lines.slice(1, -1).join("\n");
    return change(text, start, end, body, start, start + body.length);
  }
  const body = lines.join("\n");
  return change(text, start, end, "```\n" + body + "\n```", start + 4, start + 4 + body.length);
}

const LIST_ITEM = /^(\s*)(?:[-*+]|\d{1,9}[.)])\s+/;
const QUOTE = /^(\s*)>\s?/;
const HEADING = /^(\s*)(#{1,6})\s+/;

/**
 * Toggle a line marker on every line of the selection: removed when all
 * non-blank lines have it, added (after the indentation) otherwise. Blank
 * lines are left alone, except inside a quote, which they would split.
 */
function linePrefix(text: string, from: number, to: number, existing: RegExp, prefix: string, blankLinesToo: boolean): TextChange {
  const { start, end } = lineRange(text, from, to);
  const lines = text.slice(start, end).split("\n");
  const content = lines.filter((l) => l.trim() !== "");
  const remove = content.length > 0 && content.every((l) => existing.test(l));
  const next = lines.map((line) => {
    if (remove) return line.replace(existing, "$1");
    if (line.trim() === "") return blankLinesToo && lines.length > 1 ? prefix.trimEnd() : lines.length === 1 ? prefix : line;
    const indent = /^\s*/.exec(line)![0];
    // A list item becoming a quote (or the other way round) keeps its own marker.
    return indent + prefix + line.slice(indent.length);
  });
  return relines(text, start, end, lines, next, from, to, existing);
}

/** Cycle the heading level of the selected lines: none → # → ## → ### → none. */
function heading(text: string, from: number, to: number): TextChange {
  const { start, end } = lineRange(text, from, to);
  const lines = text.slice(start, end).split("\n");
  const first = lines.find((l) => l.trim() !== "") ?? "";
  const level = HEADING.exec(first)?.[2]!.length ?? 0;
  const target = level >= 3 ? 0 : level + 1;
  const next = lines.map((line) => {
    if (line.trim() === "" && lines.length > 1) return line;
    const bare = line.replace(HEADING, "$1");
    const indent = /^\s*/.exec(bare)![0];
    return target === 0 ? bare : `${indent}${"#".repeat(target)} ${bare.slice(indent.length)}`;
  });
  return relines(text, start, end, lines, next, from, to, HEADING);
}

/**
 * Replace lines `start..end` with `next`. A cursor on a single line keeps its
 * place in the text after the line's marker (`marker` measures it); a
 * selection grows to cover the new lines.
 */
function relines(text: string, start: number, end: number, lines: string[], next: string[], from: number, to: number, marker: RegExp): TextChange {
  const insert = next.join("\n");
  if (from === to && lines.length === 1) {
    const markerLength = (line: string) => marker.exec(line)?.[0].length ?? 0;
    const before = markerLength(lines[0]!);
    const after = markerLength(next[0]!);
    const column = from - start;
    const at = column >= before ? column - before + after : after;
    return change(text, start, end, insert, start + Math.min(at, next[0]!.length));
  }
  return change(text, start, end, insert, start, start + insert.length);
}

const URL_LIKE = /^(?:https?:\/\/|mailto:)\S+$/i;
const MARKDOWN_LINK = /^\[([^\]]*)\]\(([^)\s]*)(?:\s+"[^"]*")?\)$/;

function link(text: string, from: number, to: number): TextChange {
  const inner = text.slice(from, to);
  const existing = MARKDOWN_LINK.exec(inner);
  if (existing) {
    const label = existing[1]!;
    return change(text, from, to, label, from, from + label.length);
  }
  if (URL_LIKE.test(inner.trim())) {
    const insert = `[link text](${inner.trim()})`;
    return change(text, from, to, insert, from + 1, from + 1 + "link text".length);
  }
  const label = inner || "link text";
  const insert = `[${label}](https://)`;
  // A label the user selected is done; the address still needs typing.
  return inner ? change(text, from, to, insert, from + label.length + 3, from + insert.length - 1) : change(text, from, to, insert, from + 1, from + 1 + label.length);
}
