// Paging a capability URL with Range requests. The protocol handler
// buffers every response, so one ranged response is capped at 1 MiB;
// we ask for less. A server that ignores Range (200) hands us the whole file.

/** Bytes per Range request (well under the handler's 1 MiB cap). */
export const CHUNK = 256 * 1024;

export interface FetchLike {
  (url: string, init: { headers: Record<string, string>; signal?: AbortSignal }): Promise<{
    status: number;
    ok: boolean;
    headers: { get(name: string): string | null };
    arrayBuffer(): Promise<ArrayBuffer>;
  }>;
}

/** `bytes 0-99/1234` → `{ start: 0, end: 99, total: 1234 }` (`total` null for `*`). */
export function parseContentRange(header: string | null): { start: number; end: number; total: number | null } | null {
  const m = /^bytes (\d+)-(\d+)\/(\d+|\*)$/.exec(header?.trim() ?? "");
  if (!m) return null;
  return { start: Number(m[1]), end: Number(m[2]), total: m[3] === "*" ? null : Number(m[3]) };
}

export class RangeError416 extends Error {}

/** Sequential reader over a capability URL; `knownSize` (from the entry) stands in when `Content-Range` is not exposed. */
export class RangeSource {
  private chunks: Uint8Array[] = [];
  private bytes = 0;
  private size: number | null;
  private finished = false;

  constructor(
    readonly url: string,
    knownSize: number | null,
    private readonly fetcher: FetchLike = (u, i) => fetch(u, i),
    readonly chunk = CHUNK,
  ) {
    this.size = knownSize;
  }

  get loaded(): number {
    return this.bytes;
  }

  /** Total size if known. */
  get total(): number | null {
    return this.size;
  }

  get done(): boolean {
    return this.finished || (this.size !== null && this.bytes >= this.size);
  }

  /** Everything loaded so far, as one array (copies; call when it changed). */
  data(): Uint8Array {
    if (this.chunks.length === 1) return this.chunks[0]!;
    const out = new Uint8Array(this.bytes);
    let o = 0;
    for (const c of this.chunks) {
      out.set(c, o);
      o += c.length;
    }
    this.chunks = [out];
    return out;
  }

  /** Fetch the next `chunk` bytes; returns them (empty at the end). */
  async next(signal?: AbortSignal): Promise<Uint8Array> {
    if (this.done) return new Uint8Array(0);
    const start = this.bytes;
    const end = start + this.chunk - 1;
    const res = await this.fetcher(this.url, { headers: { Range: `bytes=${start}-${end}` }, signal });
    if (res.status === 416) {
      this.finished = true;
      return new Uint8Array(0);
    }
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    let body = new Uint8Array(await res.arrayBuffer());
    if (res.status === 200) {
      // Range ignored: this is the whole resource from byte 0.
      body = body.subarray(start);
      this.size = start + body.length;
      this.finished = true;
    } else {
      const range = parseContentRange(res.headers.get("Content-Range"));
      if (range?.total != null) this.size = range.total;
      if (range && range.start !== start) throw new Error(`server answered bytes ${range.start}- for ${start}-`);
      // Without a size, a short chunk is the last one.
      if (body.length === 0 || (this.size === null && body.length < this.chunk)) this.finished = true;
    }
    if (body.length) {
      this.chunks.push(body);
      this.bytes += body.length;
    }
    return body;
  }
}
