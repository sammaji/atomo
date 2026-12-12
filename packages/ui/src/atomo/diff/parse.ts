// Unified diffs (`git diff`, `diff -u`) as data, plus the patches a git UI
// feeds to `git apply --cached` to stage one hunk or a few lines of it.
// Pure and DOM-free; never throws on malformed input.

export interface DiffLine {
  /** `meta`: the `\ No newline at end of file` marker. */
  kind: "context" | "add" | "del" | "meta";
  text: string;
  oldNo: number | null;
  newNo: number | null;
}

export interface DiffHunk {
  /** The `@@ … @@` line, verbatim. */
  header: string;
  oldStart: number;
  oldLines: number;
  newStart: number;
  newLines: number;
  /** Text after the closing `@@` (usually the enclosing function). */
  section?: string;
  lines: DiffLine[];
}

export type DiffFileStatus = "modified" | "added" | "deleted" | "renamed" | "binary";

export interface DiffFile {
  oldPath: string | null;
  newPath: string | null;
  /** The path to show: the new one, or the old one for deletions. */
  path: string;
  status: DiffFileStatus;
  /** `diff --git`, mode, rename, index, `---` and `+++` lines, verbatim. */
  headerLines: string[];
  hunks: DiffHunk[];
}

export interface SplitRow {
  left: DiffLine | null;
  right: DiffLine | null;
}

export interface DiffStats {
  files: number;
  additions: number;
  deletions: number;
}

const HUNK = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@ ?(.*)$/;

/** Unquote a C-style quoted git path (`"a/sp\303\244ce"`). */
function unquote(raw: string): string {
  const s = raw.trim();
  if (!(s.length >= 2 && s.startsWith('"') && s.endsWith('"'))) return s;
  const bytes: number[] = [];
  const body = s.slice(1, -1);
  const escapes: Record<string, number> = { n: 10, t: 9, r: 13, b: 8, f: 12, a: 7, v: 11, '"': 34, "\\": 92 };
  for (let i = 0; i < body.length; i++) {
    const c = body[i]!;
    if (c !== "\\" || i + 1 >= body.length) {
      bytes.push(...new TextEncoder().encode(c));
      continue;
    }
    const n = body[i + 1]!;
    if (/[0-7]/.test(n)) {
      const oct = /^[0-7]{1,3}/.exec(body.slice(i + 1))![0];
      bytes.push(parseInt(oct, 8) & 0xff);
      i += oct.length;
    } else {
      bytes.push(escapes[n] ?? n.charCodeAt(0));
      i += 1;
    }
  }
  return new TextDecoder().decode(new Uint8Array(bytes));
}

/** A `---`/`+++` path: null for `/dev/null`, `a/`/`b/` prefix and trailing timestamp removed. */
function filePath(raw: string, prefix: "a/" | "b/"): string | null {
  let s = raw.trim();
  if (!s.startsWith('"')) {
    // `diff -u` appends a tab and a timestamp.
    const tab = s.indexOf("\t");
    if (tab >= 0) s = s.slice(0, tab);
  }
  s = unquote(s);
  if (s === "/dev/null") return null;
  return s.startsWith(prefix) ? s.slice(prefix.length) : s;
}

/** The two paths of `diff --git a/x b/y`; ambiguous unquoted names with spaces are split in the middle. */
function gitHeaderPaths(rest: string): [string | null, string | null] {
  const s = rest.trim();
  if (s.startsWith('"')) {
    const end = s.indexOf('"', 1);
    let close = end;
    while (close > 0 && s[close - 1] === "\\") close = s.indexOf('"', close + 1);
    if (close < 0) return [null, null];
    return [filePath(s.slice(0, close + 1), "a/"), filePath(s.slice(close + 1), "b/")];
  }
  const quoted = s.indexOf(' "');
  if (quoted >= 0) return [filePath(s.slice(0, quoted), "a/"), filePath(s.slice(quoted + 1), "b/")];
  const at = s.indexOf(" b/");
  if (at >= 0) return [filePath(s.slice(0, at), "a/"), filePath(s.slice(at + 1), "b/")];
  const mid = Math.floor(s.length / 2);
  return [filePath(s.slice(0, mid), "a/"), filePath(s.slice(mid + 1), "b/")];
}

interface Building {
  file: DiffFile;
  /** Header lines are still being read (no hunk yet). */
  inHeader: boolean;
  renamed: boolean;
  added: boolean;
  deleted: boolean;
  binary: boolean;
}

function newFile(): Building {
  return { file: { oldPath: null, newPath: null, path: "", status: "modified", headerLines: [], hunks: [] }, inHeader: true, renamed: false, added: false, deleted: false, binary: false };
}

function finish(b: Building): DiffFile {
  const f = b.file;
  if (b.binary) f.status = "binary";
  else if (b.added || (f.oldPath === null && f.newPath !== null)) f.status = "added";
  else if (b.deleted || (f.newPath === null && f.oldPath !== null)) f.status = "deleted";
  else if (b.renamed || (f.oldPath !== null && f.newPath !== null && f.oldPath !== f.newPath)) f.status = "renamed";
  f.path = f.newPath ?? f.oldPath ?? "";
  return f;
}

/** Parse `git diff` or `diff -u` output into files and hunks. */
export function parseUnifiedDiff(text: string): DiffFile[] {
  const files: DiffFile[] = [];
  if (typeof text !== "string" || text.length === 0) return files;
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  let cur: Building | null = null;
  let hunk: DiffHunk | null = null;
  let oldNo = 0;
  let newNo = 0;
  // Lines still expected by the current hunk's header counts.
  let oldLeft = 0;
  let newLeft = 0;

  const close = () => {
    if (cur && (cur.file.oldPath !== null || cur.file.newPath !== null || cur.file.hunks.length > 0)) files.push(finish(cur));
    cur = null;
    hunk = null;
  };

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]!;
    const inHunk = hunk !== null && (oldLeft > 0 || newLeft > 0);

    if (inHunk && hunk) {
      const h: DiffHunk = hunk;
      const mark = line[0];
      if (mark === " " || line === "") {
        h.lines.push({ kind: "context", text: line.slice(1), oldNo: oldNo++, newNo: newNo++ });
        oldLeft--;
        newLeft--;
        continue;
      }
      if (mark === "-") {
        h.lines.push({ kind: "del", text: line.slice(1), oldNo: oldNo++, newNo: null });
        oldLeft--;
        continue;
      }
      if (mark === "+") {
        h.lines.push({ kind: "add", text: line.slice(1), oldNo: null, newNo: newNo++ });
        newLeft--;
        continue;
      }
      if (mark === "\\") {
        h.lines.push({ kind: "meta", text: line, oldNo: null, newNo: null });
        continue;
      }
      // A truncated hunk: fall through and read the line as a header.
      oldLeft = newLeft = 0;
    }

    if (line.startsWith("\\") && hunk) {
      (hunk as DiffHunk).lines.push({ kind: "meta", text: line, oldNo: null, newNo: null });
      continue;
    }

    if (line.startsWith("diff --git ")) {
      close();
      cur = newFile();
      cur.file.headerLines.push(line);
      const [a, b] = gitHeaderPaths(line.slice("diff --git ".length));
      cur.file.oldPath = a;
      cur.file.newPath = b;
      continue;
    }

    const m = HUNK.exec(line);
    if (m) {
      if (!cur) cur = newFile();
      const c: Building = cur;
      c.inHeader = false;
      const h: DiffHunk = {
        header: line,
        oldStart: Number(m[1]),
        oldLines: m[2] === undefined ? 1 : Number(m[2]),
        newStart: Number(m[3]),
        newLines: m[4] === undefined ? 1 : Number(m[4]),
        lines: [],
      };
      const section = m[5]?.trim();
      if (section) h.section = section;
      c.file.hunks.push(h);
      hunk = h;
      oldNo = h.oldStart;
      newNo = h.newStart;
      oldLeft = h.oldLines;
      newLeft = h.newLines;
      continue;
    }

    if (line.startsWith("--- ") && lines[i + 1]?.startsWith("+++ ")) {
      // A plain `diff -u` file starts here; in a git diff it belongs to the current header.
      if (!cur || !cur.inHeader) {
        close();
        cur = newFile();
      }
      const c: Building = cur;
      const next = lines[i + 1]!;
      c.file.headerLines.push(line, next);
      const a = filePath(line.slice(4), "a/");
      const b = filePath(next.slice(4), "b/");
      c.file.oldPath = a;
      c.file.newPath = b;
      if (a === null) c.added = true;
      if (b === null) c.deleted = true;
      i++;
      continue;
    }

    if (!cur || !cur.inHeader) continue;
    const c: Building = cur;
    if (line.startsWith("new file mode")) c.added = true;
    else if (line.startsWith("deleted file mode")) c.deleted = true;
    else if (line.startsWith("rename from ")) {
      c.renamed = true;
      c.file.oldPath = unquote(line.slice("rename from ".length));
    } else if (line.startsWith("rename to ")) {
      c.renamed = true;
      c.file.newPath = unquote(line.slice("rename to ".length));
    } else if (line.startsWith("Binary files ") || line === "GIT binary patch") c.binary = true;
    else if (!/^(old mode|new mode|index |similarity index|dissimilarity index|copy from|copy to)/.test(line)) continue;
    c.file.headerLines.push(line);
  }
  close();
  return files;
}

function hunkHeader(oldStart: number, oldLines: number, newStart: number, newLines: number, section?: string): string {
  return `@@ -${oldStart},${oldLines} +${newStart},${newLines} @@${section ? ` ${section}` : ""}`;
}

/** The header lines `git apply` needs (no binary or index noise it can't use). */
function patchHeader(file: DiffFile): string[] {
  const out = file.headerLines.filter((l) => !l.startsWith("Binary files ") && l !== "GIT binary patch");
  if (!out.some((l) => l.startsWith("--- "))) {
    out.push(`--- ${file.oldPath === null ? "/dev/null" : `a/${file.oldPath}`}`, `+++ ${file.newPath === null ? "/dev/null" : `b/${file.newPath}`}`);
  }
  return out;
}

function lineText(l: DiffLine): string {
  switch (l.kind) {
    case "context":
      return ` ${l.text}`;
    case "add":
      return `+${l.text}`;
    case "del":
      return `-${l.text}`;
    case "meta":
      return l.text;
  }
}

/** A patch of one hunk of `file` (for `git apply --cached`, or `--reverse` to unstage). */
export function hunkPatch(file: DiffFile, hunkIndex: number): string {
  const h = file.hunks[hunkIndex];
  if (!h) return "";
  return [...patchHeader(file), h.header, ...h.lines.map(lineText)].join("\n") + "\n";
}

/**
 * A patch of only the chosen change lines of a hunk (indices into
 * `hunk.lines`): unchosen additions are left out and unchosen deletions stay
 * as context, so the rest of the hunk is untouched. "" when no chosen line is
 * a change.
 */
export function linesPatch(file: DiffFile, hunkIndex: number, lineIndices: readonly number[]): string {
  const h = file.hunks[hunkIndex];
  if (!h) return "";
  const chosen = new Set(lineIndices.filter((i) => h.lines[i]?.kind === "add" || h.lines[i]?.kind === "del"));
  if (chosen.size === 0) return "";
  const body: string[] = [];
  let oldLines = 0;
  let newLines = 0;
  // A no-newline marker belongs to the line before it; it goes only if that line went.
  let lastKept = false;
  h.lines.forEach((l, i) => {
    if (l.kind === "meta") {
      if (lastKept) body.push(l.text);
      return;
    }
    if (l.kind === "context" || (l.kind === "del" && !chosen.has(i))) {
      body.push(` ${l.text}`);
      oldLines++;
      newLines++;
      lastKept = true;
    } else if (l.kind === "del") {
      body.push(`-${l.text}`);
      oldLines++;
      lastKept = true;
    } else if (chosen.has(i)) {
      body.push(`+${l.text}`);
      newLines++;
      lastKept = true;
    } else {
      lastKept = false;
    }
  });
  return [...patchHeader(file), hunkHeader(h.oldStart, oldLines, h.newStart, newLines, h.section), ...body].join("\n") + "\n";
}

/** Side-by-side rows: a run of deletions is paired with the additions that follow it. */
export function splitRows(hunk: DiffHunk): SplitRow[] {
  const rows: SplitRow[] = [];
  const lines = hunk.lines;
  let i = 0;
  while (i < lines.length) {
    const l = lines[i]!;
    if (l.kind === "context" || l.kind === "meta") {
      rows.push({ left: l, right: l });
      i++;
      continue;
    }
    const dels: DiffLine[] = [];
    const adds: DiffLine[] = [];
    while (i < lines.length && lines[i]!.kind === "del") dels.push(lines[i++]!);
    while (i < lines.length && lines[i]!.kind === "add") adds.push(lines[i++]!);
    for (let k = 0; k < Math.max(dels.length, adds.length); k++) rows.push({ left: dels[k] ?? null, right: adds[k] ?? null });
  }
  return rows;
}

export function diffStats(files: readonly DiffFile[]): DiffStats {
  let additions = 0;
  let deletions = 0;
  for (const f of files) {
    for (const h of f.hunks) {
      for (const l of h.lines) {
        if (l.kind === "add") additions++;
        else if (l.kind === "del") deletions++;
      }
    }
  }
  return { files: files.length, additions, deletions };
}
