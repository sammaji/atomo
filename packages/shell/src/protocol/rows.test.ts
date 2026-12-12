import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { decodeRows, encodeRows } from "./rows";

describe("decodeRows", () => {
  it("decodes the window written by the Rust encoder", () => {
    // Written by `cargo test -p atomo-protocol` (rows::tests::fixture_for_typescript).
    const file = readFileSync(new URL("./generated/rows-fixture.bin", import.meta.url));
    const w = decodeRows(file.buffer.slice(file.byteOffset, file.byteOffset + file.byteLength));
    expect([w.generation, w.total, w.start]).toEqual([42, 1000, 10]);
    expect(w.rows).toEqual([
      { id: 7, name: "a.txt", kind: "file", size: 1234, modified: 1_700_000_000_000, hidden: false },
      { id: 65_537, name: "Ünïcødé 日本 dir", kind: "directory", size: 0, modified: 0, hidden: true },
      { id: 3, name: "big.iso", kind: "symlink", size: 5_000_000_000, modified: -1000, hidden: false },
    ]);
  });

  it("round-trips the test encoder", () => {
    const rows = [{ id: 1, name: "x", kind: "special" as const, size: 2, modified: 3, hidden: false }];
    expect(decodeRows(encodeRows(1, 2, 3, rows)).rows).toEqual(rows);
  });

  it("rejects garbage", () => {
    expect(() => decodeRows(new ArrayBuffer(8))).toThrow();
  });
});
