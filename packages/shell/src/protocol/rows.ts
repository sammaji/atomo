// Decoder for the binary row window returned by `listing_rows`.
// Mirror of crates/atomo-protocol/src/rows.rs; keep the two in sync.

import type { EntryKind } from "./generated/EntryKind";
import type { Row } from "./generated/Row";

const MAGIC = 0x31305241; // "AR01" little-endian
const HEADER_LEN = 20;
const ROW_FIXED_LEN = 24;
const KINDS: EntryKind[] = ["file", "directory", "symlink", "special"];

export interface RowWindow {
  generation: number;
  total: number;
  start: number;
  rows: Row[];
}

const utf8 = new TextDecoder();

export function decodeRows(buf: ArrayBuffer): RowWindow {
  const view = new DataView(buf);
  if (buf.byteLength < HEADER_LEN || view.getUint32(0, true) !== MAGIC) {
    throw new Error("listing_rows: bad window encoding");
  }
  const generation = view.getUint32(4, true);
  const total = view.getUint32(8, true);
  const start = view.getUint32(12, true);
  const count = view.getUint32(16, true);
  const bytes = new Uint8Array(buf);
  const rows: Row[] = new Array(count);
  let o = HEADER_LEN;
  for (let i = 0; i < count; i++) {
    const nameLen = view.getUint16(o + 6, true);
    const nameStart = o + ROW_FIXED_LEN;
    rows[i] = {
      id: view.getUint32(o, true),
      kind: KINDS[view.getUint8(o + 4)] ?? "file",
      hidden: (view.getUint8(o + 5) & 1) !== 0,
      size: view.getFloat64(o + 8, true),
      modified: view.getFloat64(o + 16, true),
      name: utf8.decode(bytes.subarray(nameStart, nameStart + nameLen)),
    };
    o = nameStart + nameLen;
  }
  return { generation, total, start, rows };
}

/** Test helper: the same layout the Rust encoder writes. */
export function encodeRows(generation: number, total: number, start: number, rows: Row[]): ArrayBuffer {
  const enc = new TextEncoder();
  const names = rows.map((r) => enc.encode(r.name));
  const len = HEADER_LEN + rows.length * ROW_FIXED_LEN + names.reduce((n, b) => n + b.length, 0);
  const buf = new ArrayBuffer(len);
  const view = new DataView(buf);
  const bytes = new Uint8Array(buf);
  view.setUint32(0, MAGIC, true);
  view.setUint32(4, generation, true);
  view.setUint32(8, total, true);
  view.setUint32(12, start, true);
  view.setUint32(16, rows.length, true);
  let o = HEADER_LEN;
  rows.forEach((r, i) => {
    const name = names[i]!;
    view.setUint32(o, r.id, true);
    view.setUint8(o + 4, KINDS.indexOf(r.kind));
    view.setUint8(o + 5, r.hidden ? 1 : 0);
    view.setUint16(o + 6, name.length, true);
    view.setFloat64(o + 8, r.size, true);
    view.setFloat64(o + 16, r.modified, true);
    bytes.set(name, o + ROW_FIXED_LEN);
    o += ROW_FIXED_LEN + name.length;
  });
  return buf;
}
