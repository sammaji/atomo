// Subscription store over one kernel listing.
//
// The kernel owns the listing; this store only caches row pages for the
// current generation and tells React when something changed. Views read it
// through useSyncExternalStore and ask for the pages they need via `ensure`.

import { call, listingRows, subscribe } from "../kernel";
import { decodeRows } from "../protocol/rows";
import type { FindResult } from "../protocol/generated/FindResult";
import type { ListingEvent } from "../protocol/generated/ListingEvent";
import type { ListingSpec } from "../protocol/generated/ListingSpec";
import type { OpenResult } from "../protocol/generated/OpenResult";
import type { Row } from "../protocol/generated/Row";
import type { ListingHandle, ListingState } from "@atomo/sdk";

export const PAGE_SIZE = 256;
const MAX_PAGES = 400; // ~100k rows cached

export type { ListingState };

export const DEFAULT_SPEC: ListingSpec = {
  sort: "name",
  direction: "asc",
  directoriesFirst: true,
  showHidden: false,
  filter: "",
};

type Listener = () => void;

export class ListingStore implements ListingHandle {
  private state: ListingState = {
    uri: "",
    spec: DEFAULT_SPEC,
    listingId: null,
    status: "idle",
    error: null,
    generation: 0,
    total: 0,
    loaded: 0,
  };
  private pages = new Map<number, Row[]>();
  /** Previous generation's pages, shown until fresh ones arrive (avoids blank flashes). */
  private stale = new Map<number, Row[]>();
  private inflight = new Set<number>();
  private listeners = new Set<Listener>();
  private openSeq = 0;
  private version = 0;
  private resetWaiters: Array<(s: ListingState) => void> = [];

  subscribe = (l: Listener): (() => void) => {
    this.listeners.add(l);
    return () => this.listeners.delete(l);
  };

  /** Changes whenever state or any cached row changes. */
  getVersion = (): number => this.version;

  getState = (): ListingState => this.state;

  private notify() {
    this.version++;
    for (const l of this.listeners) l();
  }

  private set(patch: Partial<ListingState>) {
    this.state = { ...this.state, ...patch };
    this.notify();
  }

  async open(uri: string, spec: ListingSpec = this.state.spec): Promise<void> {
    const previous = this.state.listingId;
    if (previous !== null) void call("listing.close", { listingId: previous });
    this.pages.clear();
    this.stale.clear();
    this.inflight.clear();
    const seq = ++this.openSeq;
    this.set({
      uri,
      spec,
      listingId: null,
      status: "loading",
      error: null,
      generation: 0,
      total: 0,
      loaded: 0,
    });
    // Events for this listing only: a slow old listing must not touch the new one.
    let listingId: number | null = null;
    const early: ListingEvent[] = [];
    const onEvent = (ev: ListingEvent) => {
      if (listingId === null) early.push(ev);
      else if (this.state.listingId === listingId) this.onEvent(ev);
    };
    try {
      const result = await subscribe<OpenResult, ListingEvent>("listing.open", { uri, spec }, onEvent);
      listingId = result.listingId;
    } catch (e) {
      if (seq === this.openSeq) this.set({ status: "error", error: errorMessage(e) });
      return;
    }
    if (seq !== this.openSeq) {
      // Superseded by a newer open() while this one was in flight.
      void call("listing.close", { listingId });
      return;
    }
    this.set({ listingId });
    for (const ev of early) this.onEvent(ev);
  }

  close() {
    if (this.state.listingId !== null) void call("listing.close", { listingId: this.state.listingId });
    this.set({ listingId: null, status: "idle" });
  }

  async setSpec(spec: ListingSpec): Promise<void> {
    this.set({ spec });
    if (this.state.listingId === null) return;
    await call("listing.setSpec", { listingId: this.state.listingId, spec });
  }

  async find(prefix: string, from: number): Promise<number | null> {
    if (this.state.listingId === null) return null;
    const r = await call<FindResult>("listing.find", { listingId: this.state.listingId, prefix, from });
    return r.index;
  }

  /** Resolves on the next Reset (e.g. to wait for a change to show up in the listing). */
  nextReset(): Promise<ListingState> {
    return new Promise((resolve) => this.resetWaiters.push(resolve));
  }

  private onEvent(ev: ListingEvent) {
    switch (ev.type) {
      case "reset": {
        if (ev.generation <= this.state.generation) return;
        // Keep the newest view we have as the fallback while the new generation loads.
        this.stale = this.pages.size > 0 ? this.pages : this.stale;
        this.pages = new Map();
        this.inflight.clear();
        if (ev.rows) {
          for (let p = 0; p * PAGE_SIZE < ev.rows.length; p++) {
            this.pages.set(p, ev.rows.slice(p * PAGE_SIZE, (p + 1) * PAGE_SIZE));
          }
        }
        this.set({
          generation: ev.generation,
          total: ev.total,
          loaded: ev.loaded,
        });
        const waiters = this.resetWaiters;
        this.resetWaiters = [];
        for (const w of waiters) w(this.state);
        break;
      }
      case "complete":
        this.set({ status: "complete", total: ev.total, loaded: ev.loaded });
        break;
      case "error":
        this.set({ status: "error", error: ev.message });
        break;
    }
  }

  /** The row at `index` in the current view, or a stale stand-in, or undefined. */
  getRow(index: number): { row: Row; fresh: boolean } | undefined {
    const page = Math.floor(index / PAGE_SIZE);
    const offset = index - page * PAGE_SIZE;
    const fresh = this.pages.get(page)?.[offset];
    if (fresh) return { row: fresh, fresh: true };
    const stale = this.stale.get(page)?.[offset];
    return stale ? { row: stale, fresh: false } : undefined;
  }

  /** True when every row in [start, end) is cached for the current generation. */
  hasRange(start: number, end: number): boolean {
    for (let p = Math.floor(start / PAGE_SIZE); p * PAGE_SIZE < end; p++) {
      if (!this.pages.has(p)) return false;
    }
    return true;
  }

  /** Index of a row ID among cached pages of the current generation. */
  indexOfId(id: number): number | undefined {
    for (const [p, rows] of this.pages) {
      const i = rows.findIndex((r) => r.id === id);
      if (i >= 0) return p * PAGE_SIZE + i;
    }
    return undefined;
  }

  /** Every row in [start, end) of the current generation, fetching what is not cached. */
  async rows(start: number, end: number): Promise<Row[]> {
    const { listingId, generation, total } = this.state;
    end = Math.min(end, total);
    if (listingId === null || generation === 0 || end <= start) return [];
    const out: Row[] = [];
    const missing: number[] = [];
    for (let p = Math.floor(start / PAGE_SIZE); p * PAGE_SIZE < end; p++) if (!this.pages.has(p)) missing.push(p);
    const fetched = new Map<number, Row[]>();
    // Bounded parallelism: big ranges (select all on 1M rows) must not flood the IPC.
    for (let i = 0; i < missing.length; i += 16) {
      await Promise.all(
        missing.slice(i, i + 16).map(async (p) => {
          const w = decodeRows(await listingRows(listingId, p * PAGE_SIZE, (p + 1) * PAGE_SIZE));
          if (w.generation !== generation) throw new Error("listing changed while reading rows");
          fetched.set(p, w.rows);
        }),
      );
    }
    for (let p = Math.floor(start / PAGE_SIZE); p * PAGE_SIZE < end; p++) {
      const rows = this.pages.get(p) ?? fetched.get(p) ?? [];
      const lo = Math.max(start - p * PAGE_SIZE, 0);
      const hi = Math.min(end - p * PAGE_SIZE, rows.length);
      for (let i = lo; i < hi; i++) out.push(rows[i]!);
    }
    return out;
  }

  /** Fetch the pages covering [start, end) that are not cached or in flight. */
  ensure(start: number, end: number) {
    const { listingId, generation, total } = this.state;
    if (listingId === null || generation === 0) return;
    end = Math.min(end, total);
    for (let p = Math.floor(start / PAGE_SIZE); p * PAGE_SIZE < end; p++) {
      if (this.pages.has(p) || this.inflight.has(p)) continue;
      this.inflight.add(p);
      listingRows(listingId, p * PAGE_SIZE, (p + 1) * PAGE_SIZE)
        .then((buf) => {
          const w = decodeRows(buf);
          // Only accept the page if it belongs to the view we are showing.
          if (this.state.listingId !== listingId || w.generation !== this.state.generation) return;
          this.inflight.delete(p);
          this.pages.set(p, w.rows);
          if (this.pages.size > MAX_PAGES) {
            const oldest = this.pages.keys().next().value;
            if (oldest !== undefined) this.pages.delete(oldest);
          }
          this.notify();
        })
        .catch((e) => {
          this.inflight.delete(p);
          console.error("[atomo] listing_rows failed", e);
        });
    }
  }
}

function errorMessage(e: unknown): string {
  if (typeof e === "object" && e !== null && "message" in e) return String((e as { message: unknown }).message);
  return String(e);
}
