// Patches for staging, unstaging and discarding single hunks or lines.
//
// `DiffView` reports a hunk index and line indices into that hunk; this
// module parses the same diff text with the same line numbering and builds
// a patch for the direction the action needs. Lines are counted exactly
// like `@atomo/ui`'s diff parser (the `\ No newline` marker is a line of its
// own), which the tests check.

export interface PatchLine {
  kind: "context" | "add" | "del" | "meta";
  /** The line as it appears in the diff, including its leading mark. */
  raw: string;
}

export interface PatchHunk {
  header: string;
  oldStart: number;
  oldLines: number;
  newStart: number;
  newLines: number;
  section: string;
  lines: PatchLine[];
}

export interface PatchFile {
  /** The new path, or the old one for a deletion. */
  path: string;
  /** Header lines up to the first hunk, as `git apply` needs them. */
  header: string[];
  binary: boolean;
  hunks: PatchHunk[];
}

const HUNK = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@ ?(.*)$/;

/** Unquote a C-quoted git path (`"tab\there"`, octal UTF-8 bytes). */
export function unquotePath(raw: string): string {
  if (!(raw.length >= 2 && raw.startsWith('"') && raw.endsWith('"'))) return raw;
  const body = raw.slice(1, -1);
  const bytes: number[] = [];
  const escapes: Record<string, number> = { n: 10, t: 9, r: 13, b: 8, f: 12, a: 7, v: 11, '"': 34, "\\": 92 };
  for (let i = 0; i < body.length; i++) {
    const c = body[i]!;
    if (c !== "\\" || i + 1 >= body.length) {
      bytes.push(...new TextEncoder().encode(c));
      continue;
    }
    const n = body[i + 1]!;
    const oct = /^[0-7]{1,3}/.exec(body.slice(i + 1));
    if (oct) {
      bytes.push(parseInt(oct[0], 8) & 0xff);
      i += oct[0].length;
    } else {
      bytes.push(escapes[n] ?? n.charCodeAt(0));
      i += 1;
    }
  }
  return new TextDecoder().decode(new Uint8Array(bytes));
}

function headerPath(line: string): string | null {
  let s = line.slice(4);
  if (!s.startsWith('"')) {
    const tab = s.indexOf("\t");
    if (tab >= 0) s = s.slice(0, tab);
  }
  s = unquotePath(s.trim());
  if (s === "/dev/null") return null;
  return s.replace(/^[ab]\//, "");
}

/**
 * The `b/` path of `diff --git a/x b/x`, for diffs with no `---`/`+++` lines
 * (binary or mode-only changes). Both halves name the same file unless it was
 * renamed, and renames carry `rename to` lines.
 */
function gitHeaderPath(line: string): string {
  const rest = line.slice("diff --git ".length);
  if (rest.endsWith('"')) {
    const open = rest.lastIndexOf(' "');
    return open >= 0 ? unquotePath(rest.slice(open + 1)).replace(/^b\//, "") : rest;
  }
  const half = rest.slice(Math.floor(rest.length / 2) + 1);
  return half.replace(/^b\//, "");
}

/** Parse `git diff` output (one or more files). */
export function parsePatch(text: string): PatchFile[] {
  const files: PatchFile[] = [];
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  let file: PatchFile | null = null;
  let hunk: PatchHunk | null = null;
  let oldLeft = 0;
  let newLeft = 0;
  let oldPath: string | null = null;
  let newPath: string | null = null;

  const close = () => {
    if (file) {
      file.path = newPath ?? oldPath ?? file.path;
      files.push(file);
    }
    file = null;
    hunk = null;
    oldPath = newPath = null;
  };

  for (const line of lines) {
    if (hunk && (oldLeft > 0 || newLeft > 0)) {
      const h: PatchHunk = hunk;
      const mark = line[0];
      if (mark === " " || line === "") {
        h.lines.push({ kind: "context", raw: line === "" ? " " : line });
        oldLeft--;
        newLeft--;
        continue;
      }
      if (mark === "-") {
        h.lines.push({ kind: "del", raw: line });
        oldLeft--;
        continue;
      }
      if (mark === "+") {
        h.lines.push({ kind: "add", raw: line });
        newLeft--;
        continue;
      }
      if (mark === "\\") {
        h.lines.push({ kind: "meta", raw: line });
        continue;
      }
      oldLeft = newLeft = 0;
    }
    if (line.startsWith("\\") && hunk) {
      (hunk as PatchHunk).lines.push({ kind: "meta", raw: line });
      continue;
    }
    if (line.startsWith("diff --git ")) {
      close();
      file = { path: gitHeaderPath(line), header: [line], binary: false, hunks: [] };
      continue;
    }
    const m = HUNK.exec(line);
    if (m && file) {
      const f: PatchFile = file;
      oldLeft = m[2] === undefined ? 1 : Number(m[2]);
      newLeft = m[4] === undefined ? 1 : Number(m[4]);
      hunk = { header: line, oldStart: Number(m[1]), oldLines: oldLeft, newStart: Number(m[3]), newLines: newLeft, section: m[5]?.trim() ?? "", lines: [] };
      f.hunks.push(hunk);
      continue;
    }
    if (!file || (file as PatchFile).hunks.length > 0) continue;
    const f: PatchFile = file;
    if (line.startsWith("Binary files ") || line === "GIT binary patch") {
      f.binary = true;
      continue;
    }
    if (line.startsWith("--- ")) oldPath = headerPath(line);
    else if (line.startsWith("+++ ")) newPath = headerPath(line);
    else if (line.startsWith("rename from ")) oldPath = unquotePath(line.slice(12));
    else if (line.startsWith("rename to ")) newPath = unquotePath(line.slice(10));
    f.header.push(line);
  }
  close();
  return files;
}

/**
 * Which way a patch goes:
 * - `forward`: apply the chosen changes as they are (stage from the worktree diff);
 * - `reverse`: undo the chosen changes with `git apply -R` (unstage from the
 *   staged diff, or discard from the worktree diff).
 *
 * Lines that are not chosen must stay as they are on the side the patch is
 * applied to. Going forward that side is the old one, so unchosen deletions
 * become context and unchosen additions disappear; in reverse it is the new
 * one, so unchosen additions become context and unchosen deletions disappear.
 */
export type PatchDirection = "forward" | "reverse";

function hunkHeader(oldStart: number, oldLines: number, newStart: number, newLines: number, section: string): string {
  return `@@ -${oldStart},${oldLines} +${newStart},${newLines} @@${section ? ` ${section}` : ""}`;
}

function fileHeader(file: PatchFile, partial: boolean, direction: PatchDirection = "forward"): string[] {
  let out = [...file.header];
  if (!out.some((l) => l.startsWith("--- "))) {
    // Mode-only or empty-file headers have no ---/+++ lines; git apply needs them for content hunks.
    out.push(`--- a/${file.path}`, `+++ b/${file.path}`);
  }
  if (partial) {
    // Keeping some of a new file's lines while undoing the others (or some of a
    // deleted file's lines while applying the others) leaves the file in place:
    // the patch has to modify it rather than create or delete it.
    const minus = out.find((l) => l.startsWith("--- "))!;
    const plus = out.find((l) => l.startsWith("+++ "))!;
    const created = minus === "--- /dev/null";
    const deleted = plus === "+++ /dev/null";
    if ((created && direction === "reverse") || (deleted && direction === "forward")) {
      out = out
        .filter((l) => !/^(new|deleted) file mode /.test(l) && !l.startsWith("index "))
        .map((l) => (created && l === minus ? `--- ${swapPrefix(plus.slice(4), "b/", "a/")}` : !created && l === plus ? `+++ ${swapPrefix(minus.slice(4), "a/", "b/")}` : l));
    }
  }
  return out;
}

/** `b/x` → `a/x`, also inside a quoted path. */
function swapPrefix(path: string, from: string, to: string): string {
  if (path.startsWith(`"${from}`)) return `"${to}${path.slice(from.length + 1)}`;
  return path.startsWith(from) ? to + path.slice(from.length) : path;
}

/**
 * A patch of the chosen lines of one hunk (indices into its lines; `"all"`
 * for the whole hunk). "" when nothing chosen is a change.
 */
export function buildPatch(file: PatchFile, hunkIndex: number, chosen: readonly number[] | "all", direction: PatchDirection): string {
  const h = file.hunks[hunkIndex];
  if (!h) return "";
  const pick = chosen === "all" ? null : new Set(chosen);
  const isChosen = (i: number) => pick === null || pick.has(i);
  if (!h.lines.some((l, i) => (l.kind === "add" || l.kind === "del") && isChosen(i))) return "";
  const body: string[] = [];
  let oldLines = 0;
  let newLines = 0;
  // A `\ No newline` marker belongs to the line before it and goes only where that line went.
  let lastKept = false;
  h.lines.forEach((l, i) => {
    switch (l.kind) {
      case "meta":
        if (lastKept) body.push(l.raw);
        return;
      case "context":
        body.push(l.raw);
        oldLines++;
        newLines++;
        lastKept = true;
        return;
      case "del":
        if (isChosen(i)) {
          body.push(l.raw);
          oldLines++;
          lastKept = true;
        } else if (direction === "forward") {
          body.push(` ${l.raw.slice(1)}`);
          oldLines++;
          newLines++;
          lastKept = true;
        } else lastKept = false;
        return;
      case "add":
        if (isChosen(i)) {
          body.push(l.raw);
          newLines++;
          lastKept = true;
        } else if (direction === "reverse") {
          body.push(` ${l.raw.slice(1)}`);
          oldLines++;
          newLines++;
          lastKept = true;
        } else lastKept = false;
        return;
    }
  });
  const partial = h.lines.some((l, i) => (l.kind === "add" || l.kind === "del") && !isChosen(i));
  return [...fileHeader(file, partial, direction), hunkHeader(start(h.oldStart, h.oldLines, oldLines), oldLines, start(h.newStart, h.newLines, newLines), newLines, h.section), ...body].join("\n") + "\n";
}

/**
 * An empty side is addressed by the line before it (`-0,0` at the top of a
 * file), a non-empty one by its first line: a side that lost or gained all
 * its lines moves by one.
 */
function start(original: number, originalLines: number, lines: number): number {
  if (lines === 0 && originalLines > 0) return Math.max(0, original - 1);
  if (lines > 0 && originalLines === 0) return original + 1;
  return original;
}

/** The patch of the whole of `file` (every hunk), e.g. to discard all of it. */
export function filePatch(file: PatchFile): string {
  if (file.hunks.length === 0) return "";
  return [...fileHeader(file, false), ...file.hunks.flatMap((h) => [h.header, ...h.lines.map((l) => l.raw)])].join("\n") + "\n";
}

export interface TruncatedDiff {
  text: string;
  truncated: boolean;
  totalLines: number;
  shownLines: number;
}

/**
 * At most about `maxLines` lines of `text`, cut where a file or hunk starts
 * so every hunk shown is complete (and its actions still apply). A single
 * oversized hunk is cut mid-way rather than showing nothing.
 */
export function truncateDiff(text: string, maxLines: number): TruncatedDiff {
  const lines = text.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  const totalLines = lines.length;
  if (totalLines <= maxLines) return { text, truncated: false, totalLines, shownLines: totalLines };
  let cut = maxLines;
  for (let i = maxLines; i > 0; i--) {
    const l = lines[i]!;
    if (l.startsWith("diff --git ") || HUNK.test(l)) {
      cut = i;
      break;
    }
  }
  // Keep at least one hunk's worth: a cut right after a header shows nothing useful.
  if (!lines.slice(0, cut).some((l) => HUNK.test(l))) cut = maxLines;
  return { text: lines.slice(0, cut).join("\n") + "\n", truncated: true, totalLines, shownLines: cut };
}
