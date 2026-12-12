import { describe, expect, it } from "vitest";
import { CHUNK, parseContentRange, RangeSource, type FetchLike } from "./source";
import { displayLine, hexRow, looksBinary, TextLines } from "./text";

/** A fake capability URL over `data` that honours Range like the protocol handler. */
function server(data: Uint8Array, opts: { exposeContentRange?: boolean; ignoreRange?: boolean } = {}) {
  const requests: string[] = [];
  const fetcher: FetchLike = async (_url, init) => {
    const range = init.headers.Range ?? "";
    requests.push(range);
    const m = /^bytes=(\d+)-(\d+)$/.exec(range);
    if (!m || opts.ignoreRange) return resp(200, data, {});
    const start = Number(m[1]);
    if (start >= data.length) return resp(416, new Uint8Array(0), { "Content-Range": `bytes */${data.length}` });
    const end = Math.min(Number(m[2]), data.length - 1, start + (1 << 20) - 1);
    const body = data.slice(start, end + 1);
    return resp(206, body, opts.exposeContentRange === false ? {} : { "Content-Range": `bytes ${start}-${end}/${data.length}` });
  };
  return { fetcher, requests };
}
function resp(status: number, body: Uint8Array, headers: Record<string, string>) {
  return {
    status,
    ok: status >= 200 && status < 300,
    headers: { get: (n: string) => headers[n] ?? null },
    arrayBuffer: async () => body.buffer.slice(body.byteOffset, body.byteOffset + body.byteLength) as ArrayBuffer,
  };
}
const bytes = (n: number) => Uint8Array.from({ length: n }, (_, i) => 97 + (i % 26));

describe("RangeSource", () => {
  it("pages with Range requests of one chunk and stops at the end", async () => {
    const { fetcher, requests } = server(bytes(250));
    const src = new RangeSource("atomo-fs://localhost/t/a.txt", null, fetcher, 100);
    expect((await src.next()).length).toBe(100);
    expect(src.total).toBe(250);
    expect(src.done).toBe(false);
    await src.next();
    expect((await src.next()).length).toBe(50);
    expect(src.done).toBe(true);
    expect(await src.next()).toHaveLength(0);
    expect(requests).toEqual(["bytes=0-99", "bytes=100-199", "bytes=200-299"]);
    expect(new TextDecoder().decode(src.data())).toBe(new TextDecoder().decode(bytes(250)));
  });

  it("uses the known size when Content-Range is not exposed (CORS)", async () => {
    const { fetcher } = server(bytes(150), { exposeContentRange: false });
    const src = new RangeSource("u", 150, fetcher, 100);
    await src.next();
    await src.next();
    expect(src.done).toBe(true);
    expect(src.loaded).toBe(150);
  });

  it("takes a whole-file 200 as the end", async () => {
    const { fetcher } = server(bytes(150), { ignoreRange: true });
    const src = new RangeSource("u", null, fetcher, 100);
    expect((await src.next()).length).toBe(150);
    expect(src.done).toBe(true);
  });

  it("never asks for more than the handler's 1 MiB cap", () => {
    expect(CHUNK).toBeLessThanOrEqual(1 << 20);
  });

  it("parses Content-Range", () => {
    expect(parseContentRange("bytes 0-9/100")).toEqual({ start: 0, end: 9, total: 100 });
    expect(parseContentRange("bytes 0-9/*")).toEqual({ start: 0, end: 9, total: null });
    expect(parseContentRange(null)).toBeNull();
  });
});

describe("TextLines", () => {
  it("splits lines across chunks and keeps split UTF-8 characters intact", () => {
    const enc = new TextEncoder().encode("héllo\nwörld\r\nend");
    const t = new TextLines();
    t.push(enc.subarray(0, 2)); // "h" + first byte of "é"
    t.push(enc.subarray(2, 9));
    t.push(enc.subarray(9), true);
    expect(t.lines.map((l) => displayLine(l))).toEqual(["héllo", "wörld", "end"]);
    expect(t.count).toBe(3);
  });

  it("does not count the line after a final newline", () => {
    const t = new TextLines();
    t.push(new TextEncoder().encode("a\nb\n"), true);
    expect(t.count).toBe(2);
  });

  it("keeps markup as plain text", () => {
    const t = new TextLines();
    t.push(new TextEncoder().encode("<script>alert(1)</script>"), true);
    expect(t.lines[0]).toBe("<script>alert(1)</script>");
  });
});

describe("binary and hex", () => {
  it("detects NULs in the first 8000 bytes only", () => {
    expect(looksBinary(new Uint8Array([65, 0, 66]))).toBe(true);
    expect(looksBinary(new TextEncoder().encode("plain text"))).toBe(false);
    const late = new Uint8Array(9000).fill(65);
    late[8500] = 0;
    expect(looksBinary(late)).toBe(false);
  });

  it("formats rows with offset, grouped bytes and ASCII", () => {
    const data = new TextEncoder().encode("Hello, world!\n\u0001xyz");
    const r = hexRow(data, 0);
    expect(r.offset).toBe("00000000");
    expect(r.hex).toBe("48 65 6c 6c 6f 2c 20 77  6f 72 6c 64 21 0a 01 78");
    expect(r.ascii).toBe("Hello, world!..x");
    const tail = hexRow(data, 16);
    expect(tail.offset).toBe("00000010");
    expect(tail.hex).toBe("79 7a");
    expect(tail.ascii).toBe("yz");
  });

  it("cuts overlong lines and expands tabs", () => {
    expect(displayLine("a\tb")).toBe("a    b");
    expect(displayLine("x".repeat(10), 4)).toBe("xxxx …");
  });
});
