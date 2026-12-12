import { describe, expect, it } from "vitest";
import type { OpActivityEntry, OpJob } from "@atomo/sdk";
import {
  activeJobs,
  attentionKey,
  confirmationPrompt,
  emptyState,
  FADE_MS,
  overallProgress,
  pastTense,
  progressText,
  reduce,
  undoableActivityId,
  undoToast,
} from "./model";

function job(id: string, patch: Partial<OpJob> = {}): OpJob {
  return {
    id,
    kind: "copy",
    description: "Copy 3 items to Photos",
    state: "running",
    origin: { principal: "user", source: "menu", trustedGesture: true },
    createdMs: Number(id.replace(/\D/g, "")) || 1,
    progress: { itemsDone: 1, itemsTotal: 3, bytesDone: 100, bytesTotal: 300, throughput: 50, etaMs: 4000 },
    errorCount: 0,
    undoable: false,
    ...patch,
  };
}

describe("transfers store reducer (ops.jobUpdated snapshots)", () => {
  it("inserts newest first and replaces a job's snapshot in place", () => {
    let s = reduce(emptyState, { type: "update", job: job("j1"), now: 0 });
    s = reduce(s, { type: "update", job: job("j2"), now: 0 });
    expect(s.jobs.map((e) => e.job.id)).toEqual(["j2", "j1"]);
    s = reduce(s, { type: "update", job: job("j1", { progress: { ...job("j1").progress, itemsDone: 3 } }), now: 1 });
    expect(s.jobs.map((e) => e.job.id)).toEqual(["j2", "j1"]);
    expect(s.jobs[1]!.job.progress.itemsDone).toBe(3);
  });

  it("never lets an older running snapshot overwrite a finished one", () => {
    let s = reduce(emptyState, { type: "update", job: job("j1", { state: "completed" }), now: 10 });
    s = reduce(s, { type: "snapshot", jobs: [job("j1", { state: "running" })], now: 11 });
    expect(s.jobs[0]!.job.state).toBe("completed");
    s = reduce(s, { type: "update", job: job("j1", { state: "running" }), now: 12 });
    expect(s.jobs[0]!.job.state).toBe("completed");
  });

  it("takes only unfinished jobs from jobs.list at activation", () => {
    const s = reduce(emptyState, { type: "snapshot", jobs: [job("j1", { state: "completed" }), job("j2", { state: "paused" })], now: 0 });
    expect(s.jobs.map((e) => e.job.id)).toEqual(["j2"]);
  });

  it("fades completed jobs after FADE_MS; failed ones stay until cleared", () => {
    let s = reduce(emptyState, { type: "update", job: job("j1", { state: "completed" }), now: 1000 });
    s = reduce(s, { type: "update", job: job("j2", { state: "failed", failure: { code: "io", message: "x" } }), now: 1000 });
    s = reduce(s, { type: "update", job: job("j3"), now: 1000 });
    expect(reduce(s, { type: "expire", now: 1000 + FADE_MS - 1 }).jobs).toHaveLength(3);
    s = reduce(s, { type: "expire", now: 1000 + FADE_MS });
    expect(s.jobs.map((e) => e.job.id)).toEqual(["j3", "j2"]);
    s = reduce(s, { type: "clear" });
    expect(s.jobs.map((e) => e.job.id)).toEqual(["j3"]);
    expect(activeJobs(s).map((j) => j.id)).toEqual(["j3"]);
  });

  it("keeps the first finish time across repeated finished snapshots", () => {
    let s = reduce(emptyState, { type: "update", job: job("j1", { state: "completed" }), now: 5 });
    s = reduce(s, { type: "update", job: job("j1", { state: "completed" }), now: 3000 });
    expect(s.jobs[0]!.finishedAt).toBe(5);
  });
});

describe("progress", () => {
  it("sums bytes when known, else items", () => {
    expect(overallProgress([job("j1"), job("j2")])).toBeCloseTo(1 / 3);
    const noBytes = job("j3", { progress: { itemsDone: 1, itemsTotal: 4, bytesDone: 0, bytesTotal: 0, throughput: 0 } });
    expect(overallProgress([noBytes])).toBe(0.25);
    expect(overallProgress([])).toBeUndefined();
  });

  it("describes items, bytes, throughput and ETA", () => {
    const t = progressText(job("j1"));
    expect(t).toMatch(/^1 of 3 items · .* of .* · .*\/s · about 4 s left$/);
    expect(progressText(job("j1", { state: "paused" }))).not.toMatch(/left/);
  });
});

describe("attention keys", () => {
  it("are stable per plan, per failed item, and absent otherwise", () => {
    const conflict = { id: "file:///b/a", kind: "exists" as const, target: "file:///b/a", allowed: ["skip" as const] };
    expect(attentionKey(job("j1", { state: "needsResolution", planId: "p1", conflicts: [conflict] }))).toBe("j1:resolve:p1");
    expect(attentionKey(job("j1", { state: "needsResolution", planId: "p2", conflicts: [conflict] }))).toBe("j1:resolve:p2");
    expect(attentionKey(job("j1", { state: "needsConfirmation" }))).toBe("j1:confirm");
    expect(attentionKey(job("j1", { state: "waitingForDecision", pendingError: { itemId: 7, uri: "file:///x", code: "io", message: "" } }))).toBe("j1:decide:7");
    expect(attentionKey(job("j1"))).toBeNull();
  });
});

describe("circuit breaker dialog", () => {
  const names = (id: string) => (id === "acme.sync" ? "Acme Sync" : id);
  const breaker = job("j1", {
    kind: "trash",
    description: "Move 340 items to the Trash",
    state: "needsConfirmation",
    origin: { principal: "acme.sync", source: "plugin", trustedGesture: false },
    confirmation: { reason: "circuitBreaker", message: "", items: 340, bytes: 2.1e9 },
  });

  it("explains who wants to do what, with counts and size", () => {
    const p = confirmationPrompt(breaker, names, true)!;
    expect(p.title).toBe("Acme Sync wants to move 340 items (2.1 GB) to the Trash");
    expect(p.canConfirm).toBe(true);
    expect(p.destructive).toBe(true);
  });

  it("offers the confirm button only on the shell path (privileged)", () => {
    expect(confirmationPrompt(breaker, names, false)!.canConfirm).toBe(false);
  });

  it("covers confirm-trash and ignores jobs that don't wait for confirmation", () => {
    const p = confirmationPrompt({ ...breaker, origin: { principal: "user", source: "keybinding", trustedGesture: true }, confirmation: { reason: "confirmTrash", message: "", items: 2, bytes: 0 } }, names, true)!;
    expect(p.title).toBe("Move 2 items to the Trash?");
    expect(p.confirmLabel).toBe("Move to Trash");
    expect(confirmationPrompt(job("j2"), names, true)).toBeNull();
  });
});

describe("toasts and the activity log", () => {
  it("phrases finished operations", () => {
    expect(pastTense("Move 3 items to Photos")).toBe("Moved 3 items to Photos");
    expect(pastTense("Move “a.txt” to the Trash")).toBe("Moved “a.txt” to the Trash");
    expect(pastTense("Copy 2 items to Docs")).toBe("Copied 2 items to Docs");
    expect(undoToast({ kind: "undo", description: "Undo Move 3 items to Photos" })).toBe("Undid: Move 3 items to Photos");
    expect(undoToast({ kind: "redo", description: "Redo Rename “a” to “b”" })).toBe("Redid: Rename “a” to “b”");
    expect(undoToast({ kind: "copy", description: "Copy" })).toBeNull();
  });

  it("offers Undo only on the entry at the top of the undo stack", () => {
    const entry = (id: number, summary: string, patch: Partial<OpActivityEntry> = {}): OpActivityEntry => ({
      id,
      timeMs: id,
      principal: "user",
      source: "menu",
      summary,
      kind: "move",
      jobId: `j${id}`,
      state: "completed",
      items: 1,
      undoable: true,
      ...patch,
    });
    const log = [entry(3, "Move a to B", { state: "failed" }), entry(2, "Move a to B"), entry(1, "Copy c to D")];
    const stack = { undo: [{ id: 9, description: "Move a to B", createdMs: 2, partial: false }], redo: [] };
    expect(undoableActivityId(log, stack)).toBe(2);
    expect(undoableActivityId(log, { undo: [], redo: [] })).toBeNull();
    expect(undoableActivityId(log, null)).toBeNull();
  });
});
