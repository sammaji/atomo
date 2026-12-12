// Bytes → lines for the text view, and the binary/hex helpers. Text is only
// ever rendered as React text nodes; nothing here produces markup.

/** Git's heuristic: a NUL in the first 8000 bytes means binary. */
export function looksBinary(bytes: Uint8Array): boolean {
  const n = Math.min(bytes.length, 8000);
  for (let i = 0; i < n; i++) if (bytes[i] === 0) return true;
  return false;
}

/** Incremental UTF-8 decoding into lines (multi-byte characters may straddle chunks). */
export class TextLines {
  readonly lines: string[] = [""];
  private decoder = new TextDecoder("utf-8");
  private longest = 0;

  push(chunk: Uint8Array, final = false): void {
    const text = this.decoder.decode(chunk, { stream: !final });
    if (!text) return;
    const parts = text.split("\n");
    const last = this.lines.length - 1;
    this.lines[last] = this.lines[last]! + parts[0]!;
    for (let i = 1; i < parts.length; i++) this.lines.push(parts[i]!);
    for (let i = last; i < this.lines.length; i++) this.longest = Math.max(this.longest, this.lines[i]!.length);
  }

  /** Line count, not counting the empty line after a final newline. */
  get count(): number {
    const n = this.lines.length;
    return n > 1 && this.lines[n - 1] === "" ? n - 1 : n;
  }

  /** Length of the longest line (characters), for the horizontal extent. */
  get maxLength(): number {
    return this.longest;
  }
}

/** A line as displayed: no trailing CR, tabs expanded, overlong lines cut. */
export function displayLine(line: string, max = 4000): string {
  const s = line.endsWith("\r") ? line.slice(0, -1) : line;
  const t = s.includes("\t") ? s.replace(/\t/g, "    ") : s;
  return t.length > max ? `${t.slice(0, max)} …` : t;
}

export const HEX_WIDTH = 16;

const hex2 = (b: number) => (b < 16 ? "0" : "") + b.toString(16);

/** One hex dump row: offset, 16 bytes in two groups, printable ASCII. */
export function hexRow(bytes: Uint8Array, offset: number): { offset: string; hex: string; ascii: string } {
  const row = bytes.subarray(offset, offset + HEX_WIDTH);
  let hex = "";
  let ascii = "";
  for (let i = 0; i < HEX_WIDTH; i++) {
    if (i === 8) hex += " ";
    if (i < row.length) {
      const b = row[i]!;
      hex += hex2(b) + " ";
      ascii += b >= 0x20 && b < 0x7f ? String.fromCharCode(b) : ".";
    } else {
      hex += "   ";
    }
  }
  return { offset: offset.toString(16).padStart(8, "0"), hex: hex.trimEnd(), ascii };
}
