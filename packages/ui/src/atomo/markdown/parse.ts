// A small Markdown parser (CommonMark/GFM subset) producing a plain AST. It
// never passes raw HTML through: a `<script>` in the source stays the text
// "<script>". Links keep their target as data only; the renderer decides what
// a click may do. Images are reduced to their alt text, so a preview never
// fetches anything.

export type Inline =
  | { t: "text"; v: string }
  | { t: "code"; v: string }
  | { t: "em"; c: Inline[] }
  | { t: "strong"; c: Inline[] }
  | { t: "del"; c: Inline[] }
  | { t: "link"; href: string; c: Inline[] }
  | { t: "image"; alt: string; src: string }
  | { t: "br" };

export type Align = "left" | "center" | "right" | null;

export type Block =
  | { t: "h"; level: 1 | 2 | 3 | 4 | 5 | 6; c: Inline[] }
  | { t: "p"; c: Inline[] }
  | { t: "code"; lang: string; v: string }
  | { t: "quote"; c: Block[] }
  | { t: "list"; ordered: boolean; start: number; items: Array<{ checked: boolean | null; c: Block[] }> }
  | { t: "hr" }
  | { t: "table"; align: Align[]; head: Inline[][]; rows: Inline[][][] };

const FENCE = /^ {0,3}(`{3,}|~{3,})\s*([^`\s]*)[^`]*$/;
const HEADING = /^ {0,3}(#{1,6})(?:[ \t]+(.*?))?(?:[ \t]+#+)?[ \t]*$/;
const HR = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/;
const QUOTE = /^ {0,3}> ?(.*)$/;
const ITEM = /^( {0,3})([-*+]|\d{1,9}[.)])([ \t]+(.*))?$/;
const TABLE_SEP = /^ *\|? *:?-+:? *(\| *:?-+:? *)*\|? *$/;
const SETEXT = /^ {0,3}(=+|-+)[ \t]*$/;

const isBlank = (l: string) => l.trim() === "";

/** Parse a Markdown document into blocks. */
export function parseMarkdown(src: string): Block[] {
  return parseBlocks(src.replace(/\r\n?/g, "\n").split("\n"));
}

function startsBlock(line: string): boolean {
  return FENCE.test(line) || HEADING.test(line) || HR.test(line) || QUOTE.test(line) || ITEM.test(line);
}

function parseBlocks(lines: string[]): Block[] {
  const out: Block[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i]!;
    if (isBlank(line)) {
      i++;
      continue;
    }
    let m: RegExpExecArray | null;
    if ((m = FENCE.exec(line))) {
      const fence = m[1]!;
      const body: string[] = [];
      i++;
      while (i < lines.length && !new RegExp(`^ {0,3}${fence[0] === "`" ? "`" : "~"}{${fence.length},}\\s*$`).test(lines[i]!)) body.push(lines[i++]!);
      i++; // closing fence (or end of document)
      out.push({ t: "code", lang: m[2] ?? "", v: body.join("\n") });
      continue;
    }
    if ((m = HEADING.exec(line))) {
      out.push({ t: "h", level: m[1]!.length as 1, c: parseInline(m[2] ?? "") });
      i++;
      continue;
    }
    if (HR.test(line)) {
      out.push({ t: "hr" });
      i++;
      continue;
    }
    if (QUOTE.test(line)) {
      const inner: string[] = [];
      while (i < lines.length && !isBlank(lines[i]!) && (QUOTE.test(lines[i]!) || inner.length > 0)) {
        const q = QUOTE.exec(lines[i]!);
        inner.push(q ? q[1]! : lines[i]!);
        i++;
      }
      out.push({ t: "quote", c: parseBlocks(inner) });
      continue;
    }
    if ((m = ITEM.exec(line))) {
      const ordered = /\d/.test(m[2]!);
      const list: Extract<Block, { t: "list" }> = { t: "list", ordered, start: ordered ? parseInt(m[2]!, 10) : 1, items: [] };
      while (i < lines.length) {
        const im = ITEM.exec(lines[i]!);
        if (!im || /\d/.test(im[2]!) !== ordered) break;
        const indent = im[1]!.length + im[2]!.length + 1;
        const body = [im[4] ?? ""];
        i++;
        // Continuation: indented lines (nested blocks) or lazy paragraph lines.
        while (i < lines.length) {
          const l = lines[i]!;
          if (isBlank(l)) {
            if (i + 1 < lines.length && /^\s/.test(lines[i + 1]!) && !isBlank(lines[i + 1]!)) {
              body.push("");
              i++;
              continue;
            }
            break;
          }
          const leading = l.length - l.trimStart().length;
          if (leading >= Math.min(indent, 4)) body.push(l.slice(Math.min(leading, indent)));
          else if (!startsBlock(l)) body.push(l);
          else break;
          i++;
        }
        let checked: boolean | null = null;
        const task = /^\[([ xX])\][ \t]+/.exec(body[0]!);
        if (task) {
          checked = task[1] !== " ";
          body[0] = body[0]!.slice(task[0].length);
        }
        list.items.push({ checked, c: parseBlocks(body) });
        while (i < lines.length && isBlank(lines[i]!) && i + 1 < lines.length && ITEM.test(lines[i + 1]!)) i++;
      }
      out.push(list);
      continue;
    }
    if (line.includes("|") && i + 1 < lines.length && TABLE_SEP.test(lines[i + 1]!) && lines[i + 1]!.includes("-")) {
      const head = cells(line);
      const align = cells(lines[i + 1]!).map((c): Align => {
        const s = c.trim();
        return s.startsWith(":") && s.endsWith(":") ? "center" : s.endsWith(":") ? "right" : s.startsWith(":") ? "left" : null;
      });
      i += 2;
      const rows: Inline[][][] = [];
      while (i < lines.length && !isBlank(lines[i]!) && lines[i]!.includes("|")) {
        rows.push(cells(lines[i]!).map(parseInline));
        i++;
      }
      out.push({ t: "table", align, head: head.map(parseInline), rows });
      continue;
    }
    if (/^ {4}/.test(line)) {
      const body: string[] = [];
      while (i < lines.length && (/^ {4}/.test(lines[i]!) || isBlank(lines[i]!))) body.push(lines[i++]!.slice(4));
      while (body.length && isBlank(body[body.length - 1]!)) body.pop();
      out.push({ t: "code", lang: "", v: body.join("\n") });
      continue;
    }
    // Paragraph (or a setext heading).
    const para: string[] = [];
    while (i < lines.length && !isBlank(lines[i]!) && (para.length === 0 || !startsBlock(lines[i]!))) {
      const s = SETEXT.exec(lines[i]!);
      if (s && para.length > 0) {
        out.push({ t: "h", level: s[1]![0] === "=" ? 1 : 2, c: parseInline(para.join("\n")) });
        para.length = 0;
        i++;
        break;
      }
      para.push(lines[i]!.trim());
      i++;
    }
    if (para.length) out.push({ t: "p", c: parseInline(para.join("\n")) });
  }
  return out;
}

function cells(row: string): string[] {
  let s = row.trim();
  if (s.startsWith("|")) s = s.slice(1);
  if (s.endsWith("|") && !s.endsWith("\\|")) s = s.slice(0, -1);
  const out: string[] = [];
  let cur = "";
  for (let i = 0; i < s.length; i++) {
    if (s[i] === "\\" && s[i + 1] === "|") {
      cur += "|";
      i++;
    } else if (s[i] === "|") {
      out.push(cur.trim());
      cur = "";
    } else cur += s[i];
  }
  out.push(cur.trim());
  return out;
}

const ESCAPABLE = /[\\`*_{}[\]()#+\-.!~|<>]/;

/** `[text](href "title")` starting at `i` (the `[`). */
function linkAt(s: string, i: number): { text: string; href: string; end: number } | null {
  let depth = 0;
  let j = i;
  for (; j < s.length; j++) {
    if (s[j] === "\\") {
      j++;
      continue;
    }
    if (s[j] === "[") depth++;
    else if (s[j] === "]" && --depth === 0) break;
  }
  if (j >= s.length || s[j + 1] !== "(") return null;
  const m = /^\(\s*(<[^>\n]*>|[^\s()]*(?:\([^\s()]*\)[^\s()]*)*)(?:\s+(?:"[^"]*"|'[^']*'|\([^)]*\)))?\s*\)/.exec(s.slice(j + 1));
  if (!m) return null;
  const href = m[1]!.startsWith("<") ? m[1]!.slice(1, -1) : m[1]!;
  return { text: s.slice(i + 1, j), href, end: j + 1 + m[0].length };
}

/** Parse inline Markdown into nodes. */
export function parseInline(s: string): Inline[] {
  const out: Inline[] = [];
  let buf = "";
  const flush = () => {
    if (buf) out.push({ t: "text", v: buf });
    buf = "";
  };
  let i = 0;
  while (i < s.length) {
    const ch = s[i]!;
    const rest = s.slice(i);
    if (ch === "\\" && i + 1 < s.length) {
      if (s[i + 1] === "\n") {
        flush();
        out.push({ t: "br" });
        i += 2;
        continue;
      }
      if (ESCAPABLE.test(s[i + 1]!)) {
        buf += s[i + 1];
        i += 2;
        continue;
      }
    }
    if (ch === "`") {
      const m = /^(`+)([\s\S]*?[^`])\1(?!`)/.exec(rest);
      if (m) {
        flush();
        out.push({ t: "code", v: m[2]!.replace(/\n/g, " ").replace(/^ (.+) $/, "$1") });
        i += m[0].length;
        continue;
      }
    }
    if (ch === "!" && s[i + 1] === "[") {
      const l = linkAt(s, i + 1);
      if (l) {
        flush();
        out.push({ t: "image", alt: l.text, src: l.href });
        i = l.end;
        continue;
      }
    }
    if (ch === "[") {
      const l = linkAt(s, i);
      if (l) {
        flush();
        out.push({ t: "link", href: l.href, c: parseInline(l.text) });
        i = l.end;
        continue;
      }
    }
    if (ch === "<") {
      const m = /^<((?:https?|mailto):[^\s<>]+)>/i.exec(rest);
      if (m) {
        flush();
        out.push({ t: "link", href: m[1]!, c: [{ t: "text", v: m[1]! }] });
        i += m[0].length;
        continue;
      }
    }
    if (ch === "*" || ch === "_" || ch === "~") {
      const prev = i > 0 ? s[i - 1]! : " ";
      // Intraword `_` is literal (snake_case).
      if (!(ch === "_" && /[\p{L}\p{N}]/u.test(prev))) {
        const span = emphasis(s, i, ch);
        if (span) {
          flush();
          out.push(span.node);
          i = span.end;
          continue;
        }
      }
    }
    if (ch === "\n") {
      if (buf.endsWith("  ")) {
        buf = buf.trimEnd();
        flush();
        out.push({ t: "br" });
      } else buf += " ";
      i++;
      continue;
    }
    buf += ch;
    i++;
  }
  flush();
  return out;
}

function emphasis(s: string, i: number, ch: string): { node: Inline; end: number } | null {
  const double = s[i + 1] === ch;
  if (ch === "~" && !double) return null;
  const marker = double ? ch + ch : ch;
  const from = i + marker.length;
  if (from >= s.length || /\s/.test(s[from]!)) return null;
  let j = from;
  while (true) {
    j = s.indexOf(marker, j + 1);
    if (j < 0) return null;
    if (!/\s/.test(s[j - 1]!) && s[j - 1] !== "\\") {
      // `*a**b*`: a single marker must not be the start of a double one.
      if (!double && s[j + 1] === ch) {
        j++;
        continue;
      }
      const after = s[j + marker.length];
      if (ch === "_" && after && /[\p{L}\p{N}]/u.test(after)) continue;
      break;
    }
  }
  const c = parseInline(s.slice(from, j));
  const node: Inline = ch === "~" ? { t: "del", c } : double ? { t: "strong", c } : { t: "em", c };
  return { node, end: j + marker.length };
}

/**
 * Links a click may report to the owner: everything but script-bearing
 * schemes, so relative links (`other.md`, `#section`) work in an editor.
 * Control characters are stripped first because browsers ignore them in schemes.
 */
export function isFollowableLink(href: string): boolean {
  // eslint-disable-next-line no-control-regex
  const h = href.replace(/[\u0000-\u0020]/g, "").toLowerCase();
  return h.length > 0 && !/^(javascript|vbscript|data|blob|file):/.test(h);
}
