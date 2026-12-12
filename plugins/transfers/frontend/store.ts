// An external store (read with useSyncExternalStore) over the reducer in
// model.ts, plus the activity log, undo stack and interrupted jobs.

import type { OpActivityEntry, OpInterruptedJob, OpJob, OpUndoStack } from "@atomo/sdk";
import { emptyState, FADE_MS, reduce, type TransfersAction, type TransfersState } from "./model";

export type PanelTab = "transfers" | "activity";

export interface Snapshot {
  transfers: TransfersState;
  activity: readonly OpActivityEntry[];
  undoStack: OpUndoStack | null;
  interrupted: readonly OpInterruptedJob[];
  tab: PanelTab;
}

export class TransfersStore {
  private snap: Snapshot = { transfers: emptyState, activity: [], undoStack: null, interrupted: [], tab: "transfers" };
  private listeners = new Set<() => void>();
  private timer: ReturnType<typeof setTimeout> | null = null;

  constructor(private readonly now: () => number = () => Date.now()) {}

  subscribe = (l: () => void): (() => void) => {
    this.listeners.add(l);
    return () => this.listeners.delete(l);
  };

  getSnapshot = (): Snapshot => this.snap;

  private set(patch: Partial<Snapshot>) {
    this.snap = { ...this.snap, ...patch };
    for (const l of this.listeners) l();
  }

  dispatch(action: TransfersAction) {
    const transfers = reduce(this.snap.transfers, action);
    if (transfers !== this.snap.transfers) this.set({ transfers });
    this.scheduleExpiry();
  }

  update(job: OpJob) {
    this.dispatch({ type: "update", job, now: this.now() });
  }

  job(id: string): OpJob | undefined {
    return this.snap.transfers.jobs.find((e) => e.job.id === id)?.job;
  }

  setActivity(activity: readonly OpActivityEntry[]) {
    this.set({ activity });
  }

  setUndoStack(undoStack: OpUndoStack | null) {
    this.set({ undoStack });
  }

  setInterrupted(interrupted: readonly OpInterruptedJob[]) {
    this.set({ interrupted });
  }

  setTab(tab: PanelTab) {
    if (tab !== this.snap.tab) this.set({ tab });
  }

  private scheduleExpiry() {
    if (this.timer) return;
    const pending = this.snap.transfers.jobs.filter((e) => e.job.state === "completed" && e.finishedAt !== undefined);
    if (pending.length === 0) return;
    const due = Math.min(...pending.map((e) => e.finishedAt! + FADE_MS)) - this.now();
    this.timer = setTimeout(() => {
      this.timer = null;
      this.dispatch({ type: "expire", now: this.now() });
    }, Math.max(50, due));
  }

  dispose() {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.listeners.clear();
  }
}
