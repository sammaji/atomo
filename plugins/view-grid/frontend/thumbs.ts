// Grid thumbnails. The grid tells the store which entries are
// visible after every commit; the store batches what is missing into one
// `thumbnails.request` per frame (per size bucket), cancels pending ones that
// scrolled away (`thumbnails.cancel`, batched the same way) and applies results
// from the response and from `thumbnails.ready` events. Tiles subscribe to
// their own key, so a thumbnail arriving re-renders one tile. One store per
// grid instance.

import { extension, mimeGroupOf, type ThumbResult } from "@atomo/sdk";

export interface ThumbBackend {
  request(uris: string[], size: number, scale: number): Promise<ThumbResult[]>;
  cancel(uris: string[]): void;
}

export interface VisibleItem {
  uri: string;
  /** The row's `modified`: a change re-requests (the backend keys by entry version). */
  modified: number;
}

interface Entry {
  uri: string;
  state: "queued" | "pending" | "ready" | "none" | "failed";
  url?: string;
  modified: number;
}

export const thumbKey = (uri: string, size: number, scale: number) => `${size}@${scale}|${uri}`;

export class ThumbStore {
  private entries = new Map<string, Entry>();
  private listeners = new Map<string, Set<() => void>>();
  private wanted = new Set<string>();
  private queued = new Map<string, { size: number; scale: number }>();
  private cancels = new Set<string>();
  private scheduled = false;

  constructor(
    private readonly backend: ThumbBackend,
    private readonly schedule: (fn: () => void) => void = (fn) => requestAnimationFrame(fn),
    private readonly max = 3000,
  ) {}

  /** A ready thumbnail URL for a key, or null (show the icon). */
  url(key: string): string | null {
    const e = this.entries.get(key);
    return e?.state === "ready" ? (e.url ?? null) : null;
  }

  state(key: string): Entry["state"] | undefined {
    return this.entries.get(key)?.state;
  }

  subscribe(key: string, listener: () => void): () => void {
    let set = this.listeners.get(key);
    if (!set) this.listeners.set(key, (set = new Set()));
    set.add(listener);
    return () => {
      set.delete(listener);
      if (set.size === 0) this.listeners.delete(key);
    };
  }

  private notify(key: string) {
    for (const l of this.listeners.get(key) ?? []) l();
  }

  /** The `<img>` failed to load: fall back to the icon for this key. */
  markFailed(key: string): void {
    const e = this.entries.get(key);
    if (!e || e.state === "failed") return;
    e.state = "failed";
    this.notify(key);
  }

  /** Replace the visible set (one view). Requests what's missing; cancels pending items that left. */
  setVisible(items: readonly VisibleItem[], size: number, scale: number): void {
    const next = new Set<string>();
    for (const it of items) {
      const key = thumbKey(it.uri, size, scale);
      next.add(key);
      const e = this.entries.get(key);
      if (e && e.modified === it.modified) continue;
      this.entries.delete(key);
      this.entries.set(key, { uri: it.uri, state: "queued", modified: it.modified });
      this.queued.set(key, { size, scale });
      this.cancels.delete(it.uri);
      if (e) this.notify(key);
    }
    for (const key of this.wanted) {
      if (next.has(key)) continue;
      const e = this.entries.get(key);
      if (!e) continue;
      if (e.state === "queued") {
        this.queued.delete(key);
        this.entries.delete(key);
      } else if (e.state === "pending") {
        this.cancels.add(e.uri);
        this.entries.delete(key);
      }
    }
    this.wanted = next;
    if (this.queued.size || this.cancels.size) this.flushSoon();
    this.evict();
  }

  private flushSoon() {
    if (this.scheduled) return;
    this.scheduled = true;
    this.schedule(() => {
      this.scheduled = false;
      this.flush();
    });
  }

  /** Send the batched requests and cancels (normally on the next frame). */
  flush(): void {
    if (this.cancels.size) {
      this.backend.cancel([...this.cancels]);
      this.cancels.clear();
    }
    const groups = new Map<string, { size: number; scale: number; uris: string[] }>();
    for (const [key, { size, scale }] of this.queued) {
      const e = this.entries.get(key);
      if (!e || e.state !== "queued") continue;
      e.state = "pending";
      const g = `${size}@${scale}`;
      let group = groups.get(g);
      if (!group) groups.set(g, (group = { size, scale, uris: [] }));
      group.uris.push(e.uri);
    }
    this.queued.clear();
    for (const g of groups.values()) {
      this.backend.request(g.uris, g.size, g.scale).then(
        (results) => this.apply(results),
        () => {
          for (const uri of g.uris) {
            const key = thumbKey(uri, g.size, g.scale);
            const e = this.entries.get(key);
            if (e?.state === "pending") {
              e.state = "none";
              this.notify(key);
            }
          }
        },
      );
    }
  }

  /** Results from `thumbnails.request` or a `thumbnails.ready` event. */
  apply(results: readonly ThumbResult[]): void {
    for (const r of results) {
      if (r.state === "pending") continue;
      const key = thumbKey(r.uri, r.size, r.scale);
      const e = this.entries.get(key);
      // Only answers to requests still pending here (a cancelled one may still arrive).
      if (!e || e.state !== "pending") continue;
      e.state = r.state === "ready" && r.url ? "ready" : "none";
      e.url = r.url;
      this.notify(key);
    }
  }

  private evict() {
    if (this.entries.size <= this.max) return;
    for (const key of this.entries.keys()) {
      if (this.entries.size <= this.max) break;
      if (this.wanted.has(key) || this.listeners.has(key)) continue;
      this.entries.delete(key);
    }
  }
}

/**
 * Which names are worth asking for: the extensions and MIME families the
 * contributed generators declare. A generator without either (a
 * catch-all) makes every file a candidate.
 */
export function thumbnailFilter(generators: ReadonlyArray<{ selector?: { extensions?: string[]; mimeTypes?: string[] } }>): (name: string) => boolean {
  const exts = new Set<string>();
  const groups = new Set<string>();
  for (const g of generators) {
    const e = g.selector?.extensions ?? [];
    const m = g.selector?.mimeTypes ?? [];
    if (e.length === 0 && m.length === 0) return () => true;
    for (const x of e) exts.add(x.toLowerCase());
    for (const t of m) {
      const top = t.split("/")[0]!;
      if (top === "image" || top === "video" || top === "audio") groups.add(top);
      else if (t === "application/pdf") exts.add("pdf");
    }
  }
  return (name) => exts.has(extension(name)) || groups.has(mimeGroupOf(name, "file"));
}

/** Device-pixel scale for thumbnail requests (the backend accepts 1–3). */
export function thumbScale(dpr: number): number {
  return Math.max(1, Math.min(3, Math.round(dpr || 1)));
}
