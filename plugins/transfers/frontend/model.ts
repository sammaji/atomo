// The transfers model: job snapshots from `ops.jobUpdated` (and `jobs.list`
// at activation) reduced into a list the panel and status item render, plus
// the pure helpers behind the dialogs and toasts.

import { basename, formatSize, type OpActivityEntry, type OpJob, type OpJobState, type OpKind, type OpUndoStack } from "@atomo/sdk";

/** Completed jobs stay this long, then fade out. Failed and cancelled ones stay until cleared. */
export const FADE_MS = 4000;

const FINISHED: ReadonlySet<OpJobState> = new Set(["completed", "failed", "cancelled"]);

export const isFinished = (s: OpJobState): boolean => FINISHED.has(s);

export interface JobEntry {
  job: OpJob;
  /** Local clock when we saw it finish (for fading). */
  finishedAt?: number;
}

export interface TransfersState {
  /** Newest first. */
  jobs: readonly JobEntry[];
}

export type TransfersAction =
  | { type: "update"; job: OpJob; now: number }
  /** `jobs.list` at activation: only unfinished jobs are interesting. */
  | { type: "snapshot"; jobs: readonly OpJob[]; now: number }
  | { type: "expire"; now: number }
  | { type: "clear" };

export const emptyState: TransfersState = { jobs: [] };

function sortJobs(jobs: JobEntry[]): JobEntry[] {
  return jobs.sort((a, b) => b.job.createdMs - a.job.createdMs || (a.job.id < b.job.id ? 1 : -1));
}

function upsert(jobs: readonly JobEntry[], job: OpJob, now: number): readonly JobEntry[] {
  const i = jobs.findIndex((e) => e.job.id === job.id);
  const prev = i >= 0 ? jobs[i]! : undefined;
  // Snapshots of one job arrive in order, but a `jobs.list` answer may be older than an event.
  if (prev && isFinished(prev.job.state) && !isFinished(job.state)) return jobs;
  const entry: JobEntry = { job, finishedAt: isFinished(job.state) ? (prev?.finishedAt ?? now) : undefined };
  if (prev) {
    const next = jobs.slice();
    next[i] = entry;
    return next;
  }
  return sortJobs([...jobs, entry]);
}

export function reduce(state: TransfersState, action: TransfersAction): TransfersState {
  switch (action.type) {
    case "update":
      return { jobs: upsert(state.jobs, action.job, action.now) };
    case "snapshot": {
      let jobs = state.jobs;
      for (const job of action.jobs) if (!isFinished(job.state)) jobs = upsert(jobs, job, action.now);
      return jobs === state.jobs ? state : { jobs };
    }
    case "expire": {
      const jobs = state.jobs.filter((e) => !(e.job.state === "completed" && e.finishedAt !== undefined && action.now - e.finishedAt >= FADE_MS));
      return jobs.length === state.jobs.length ? state : { jobs };
    }
    case "clear": {
      const jobs = state.jobs.filter((e) => !isFinished(e.job.state));
      return jobs.length === state.jobs.length ? state : { jobs };
    }
  }
}

export function activeJobs(state: TransfersState): OpJob[] {
  return state.jobs.filter((e) => !isFinished(e.job.state)).map((e) => e.job);
}

/** 0..1 over all active jobs (bytes when known, else items), or undefined. */
export function overallProgress(jobs: readonly OpJob[]): number | undefined {
  let done = 0;
  let total = 0;
  for (const j of jobs) {
    const p = j.progress;
    if (p.bytesTotal > 0) {
      done += p.bytesDone;
      total += p.bytesTotal;
    }
  }
  if (total > 0) return Math.min(1, done / total);
  for (const j of jobs) {
    done += j.progress.itemsDone;
    total += j.progress.itemsTotal;
  }
  return total > 0 ? Math.min(1, done / total) : undefined;
}

export function jobFraction(job: OpJob): number | undefined {
  const p = job.progress;
  if (job.state === "completed") return 1;
  if (p.bytesTotal > 0) return Math.min(1, p.bytesDone / p.bytesTotal);
  if (p.itemsTotal > 0) return Math.min(1, p.itemsDone / p.itemsTotal);
  return undefined;
}

export function formatDuration(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${Math.max(1, s)} s`;
  const m = Math.round(s / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  return `${h} h ${m % 60} min`;
}

/** "12 of 340 items · 1.2 GB of 2.1 GB · 45 MB/s · about 2 min left" */
export function progressText(job: OpJob): string {
  const p = job.progress;
  const parts: string[] = [];
  if (p.itemsTotal > 0) parts.push(`${p.itemsDone.toLocaleString()} of ${p.itemsTotal.toLocaleString()} ${p.itemsTotal === 1 ? "item" : "items"}`);
  if (p.bytesTotal > 0) parts.push(`${formatSize(p.bytesDone)} of ${formatSize(p.bytesTotal)}`);
  if (job.state === "running" && p.throughput > 0) parts.push(`${formatSize(p.throughput)}/s`);
  if (job.state === "running" && p.etaMs != null && p.etaMs > 0) parts.push(`about ${formatDuration(p.etaMs)} left`);
  return parts.join(" · ");
}

export const STATE_LABELS: Record<OpJobState, string> = {
  planning: "Preparing…",
  needsResolution: "Waiting: name conflicts",
  needsConfirmation: "Waiting for your confirmation",
  queued: "Queued",
  running: "Running",
  paused: "Paused",
  waitingForDecision: "Waiting: an item failed",
  completed: "Done",
  failed: "Failed",
  cancelled: "Cancelled",
};

/**
 * A job that needs the user, as a stable key: a dialog is offered once per
 * key (a re-plan with new conflicts, or another failed item, is a new key).
 */
export function attentionKey(job: OpJob): string | null {
  switch (job.state) {
    case "needsResolution":
      return job.planId && job.conflicts?.length ? `${job.id}:resolve:${job.planId}` : null;
    case "needsConfirmation":
      return `${job.id}:confirm`;
    case "waitingForDecision":
      return job.pendingError ? `${job.id}:decide:${job.pendingError.itemId}` : null;
    default:
      return null;
  }
}

const PAST: Array<[RegExp, string]> = [
  [/^Move (.*) to the Trash$/, "Moved $1 to the Trash"],
  [/^Move /, "Moved "],
  [/^Copy /, "Copied "],
  [/^Rename /, "Renamed "],
  [/^Delete /, "Deleted "],
  [/^Link /, "Linked "],
  [/^Put Back /, "Put back "],
  [/^New Folder/, "Created folder"],
  [/^New File/, "Created file"],
];

/** "Move 3 items to Photos" → "Moved 3 items to Photos" (for toasts and the log). */
export function pastTense(description: string): string {
  for (const [re, to] of PAST) if (re.test(description)) return description.replace(re, to);
  return description;
}

/** "Undo Move 3 items to Photos" → "Undid: Move 3 items to Photos". */
export function undoToast(job: Pick<OpJob, "kind" | "description">): string | null {
  if (job.kind === "undo") return `Undid: ${job.description.replace(/^Undo /, "")}`;
  if (job.kind === "redo") return `Redid: ${job.description.replace(/^Redo /, "")}`;
  return null;
}

/** Kinds whose user-started failures the starting command reports itself (inline rename, new folder). */
export const QUICK_KINDS: ReadonlySet<OpKind> = new Set(["rename", "create-dir", "create-file"]);

/**
 * The activity entry whose "Undo" is offered: only the top of the undo
 * stack can be undone, so at most one entry (the newest matching it).
 */
export function undoableActivityId(entries: readonly OpActivityEntry[], stack: OpUndoStack | null): number | null {
  const top = stack?.undo[0];
  if (!top) return null;
  const hit = entries.find((e) => e.undoable && e.state === "completed" && e.summary === top.description);
  return hit ? hit.id : null;
}

// ---------------------------------------------------------------------------
// The circuit breaker / confirm-trash dialog. Only the shell can
// release a job (`jobs.confirm` checks the caller); a plugin context without
// privileges is never offered the confirm button.

export interface ConfirmationPrompt {
  title: string;
  message: string;
  confirmLabel: string;
  destructive: boolean;
  /** The confirm button exists (shell path only). */
  canConfirm: boolean;
}

function wantsTo(kind: OpKind, what: string): string {
  if (kind === "trash") return `move ${what} to the Trash`;
  if (kind === "delete-permanently") return `permanently delete ${what}`;
  return `overwrite ${what}`;
}

export function confirmationPrompt(job: OpJob, pluginName: (id: string) => string, privileged: boolean): ConfirmationPrompt | null {
  const c = job.confirmation;
  if (job.state !== "needsConfirmation" || !c) return null;
  const items = `${c.items.toLocaleString()} ${c.items === 1 ? "item" : "items"}`;
  const size = c.bytes > 0 ? ` (${formatSize(c.bytes)})` : "";
  if (c.reason === "confirmTrash") {
    return {
      title: `Move ${items} to the Trash?`,
      message: job.description,
      confirmLabel: "Move to Trash",
      destructive: true,
      canConfirm: privileged,
    };
  }
  const who = job.origin.principal === "user" ? "An operation" : pluginName(job.origin.principal);
  const permanent = job.kind === "delete-permanently";
  return {
    title: `${who} wants to ${wantsTo(job.kind, `${items}${size}`)}`,
    message: `“${job.description}” was not started by you directly (${job.origin.source}). It waits until you allow it.${permanent ? " This can’t be undone." : ""}`,
    confirmLabel: "Allow",
    destructive: true,
    canConfirm: privileged,
  };
}

/** "acme.sync" → its display name, "user" → "You". */
export function principalLabel(principal: string, pluginName: (id: string) => string): string {
  if (principal === "user") return "You";
  return pluginName(principal);
}

export function itemName(uri: string): string {
  try {
    return decodeURIComponent(basename(uri)) || uri;
  } catch {
    return basename(uri) || uri;
  }
}
