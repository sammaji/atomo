// The Transfers panel (slot `panel`) with its Activity tab, and the status
// bar item that summarizes running jobs and toggles the panel.

import { useSyncExternalStore } from "react";
import { usePluginContext, type OpActivityEntry, type OpJob, type ViewProps } from "@atomo/sdk";
import { Banner, Button, EmptyState, Icon, IconButton, Progress, Spinner, Tabs, Text, cn, type IconName } from "@atomo/ui";
import { pluginNamer, reportOpError } from "./actions";
import { opErrorText } from "./errors";
import { activeJobs, attentionKey, isFinished, itemName, jobFraction, overallProgress, principalLabel, progressText, STATE_LABELS, undoableActivityId } from "./model";
import type { PanelTab, Snapshot, TransfersStore } from "./store";

export interface TransfersRuntime {
  store: TransfersStore;
  reopen(jobId: string): void;
  undo(): void;
  showPanel(tab?: PanelTab): void;
  undoInterrupted(): void;
  dismissInterrupted(): void;
}

let runtime: TransfersRuntime | null = null;

export function setRuntime(r: TransfersRuntime | null) {
  runtime = r;
}

const noop = () => () => {};
const empty: Snapshot | null = null;

function useSnapshot(): Snapshot | null {
  return useSyncExternalStore(runtime?.store.subscribe ?? noop, runtime?.store.getSnapshot ?? (() => empty));
}

const KIND_ICON: Record<string, IconName> = {
  copy: "copy",
  move: "cut",
  rename: "pencil",
  "create-dir": "folder",
  "create-file": "file",
  trash: "trash",
  "delete-permanently": "trash",
  restore: "back",
  link: "symlink",
  undo: "back",
  redo: "forward",
};

const timeFormat = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" });

function JobRow({ job }: { job: OpJob }) {
  const ctx = usePluginContext();
  const call = (method: string, title: string) => void ctx.kernel.call(method, { jobId: job.id }).catch((e: unknown) => reportOpError(ctx, e, { title }));
  const name = pluginNamer(ctx);
  const finished = isFinished(job.state);
  const fraction = jobFraction(job);
  const attention = attentionKey(job) !== null;
  const failure = job.state === "failed" && job.failure ? opErrorText(job.failure.code, job.failure.message, { veto: job.veto, pluginName: name }) : null;
  const detail = progressText(job);
  return (
    <li className={cn("flex items-start gap-2.5 px-3 py-2 transition-opacity", job.state === "completed" && "opacity-60")}>
      <Icon name={KIND_ICON[job.kind] ?? "file"} size={16} className="mt-0.5 text-muted-foreground" />
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <div className="flex min-w-0 items-baseline gap-2">
          <Text truncate weight="medium" title={job.description}>
            {job.description}
          </Text>
          {job.origin.principal !== "user" && (
            <Text size="xs" tone="muted" className="shrink-0">
              by {principalLabel(job.origin.principal, name)}
            </Text>
          )}
        </div>
        {!finished && <Progress value={job.state === "planning" || job.state === "queued" ? undefined : fraction} className="my-0.5" />}
        <Text size="xs" tone={job.state === "failed" ? "danger" : attention ? "warning" : "muted"} truncate>
          {failure ? `${failure.message}${failure.detail ? ` — ${failure.detail}` : ""}` : STATE_LABELS[job.state]}
          {!failure && detail ? ` · ${detail}` : ""}
          {job.state === "running" && job.progress.current ? ` · ${itemName(job.progress.current)}` : ""}
        </Text>
        {job.errorCount > 0 && (
          <Text size="xs" tone="warning">
            {job.errorCount} {job.errorCount === 1 ? "item was" : "items were"} skipped
          </Text>
        )}
        {job.notes?.map((n, i) => (
          <Text key={i} size="xs" tone="muted">
            {n}
          </Text>
        ))}
      </div>
      <div className="flex shrink-0 items-center gap-1">
        {attention && (
          <Button size="s" variant="primary" onPress={() => runtime?.reopen(job.id)}>
            {job.state === "needsResolution" ? "Resolve…" : job.state === "needsConfirmation" ? "Review…" : "Decide…"}
          </Button>
        )}
        {job.state === "running" && (
          <Button size="s" variant="ghost" onPress={() => call("jobs.pause", "Couldn’t pause")}>
            Pause
          </Button>
        )}
        {job.state === "paused" && (
          <Button size="s" variant="ghost" onPress={() => call("jobs.resume", "Couldn’t resume")}>
            Resume
          </Button>
        )}
        {!finished && <IconButton icon="close" label="Cancel" size="s" onPress={() => call("jobs.cancel", "Couldn’t cancel")} />}
      </div>
    </li>
  );
}

function TransfersList({ snap }: { snap: Snapshot }) {
  const jobs = snap.transfers.jobs;
  const anyFinished = jobs.some((e) => isFinished(e.job.state));
  return (
    <div className="flex flex-col gap-2 p-2">
      {snap.interrupted.length > 0 && <InterruptedBanner snap={snap} />}
      {jobs.length === 0 ? (
        <EmptyState icon="download" title="No transfers" description="Copies, moves and other file operations show their progress here." />
      ) : (
        <>
          <div className="flex items-center justify-between px-1">
            <Text size="s" tone="muted">
              {jobs.length} {jobs.length === 1 ? "operation" : "operations"}
            </Text>
            <Button size="s" variant="ghost" isDisabled={!anyFinished} onPress={() => runtime?.store.dispatch({ type: "clear" })}>
              Clear
            </Button>
          </div>
          <ul className="m-0 flex list-none flex-col divide-y rounded-lg border bg-background p-0" aria-label="Transfers">
            {jobs.map((e) => (
              <JobRow key={e.job.id} job={e.job} />
            ))}
          </ul>
        </>
      )}
    </div>
  );
}

function InterruptedBanner({ snap }: { snap: Snapshot }) {
  const n = snap.interrupted.length;
  const canUndo = snap.interrupted.some((j) => j.undoId != null);
  return (
    <Banner
      tone="warning"
      title={n === 1 ? "An operation was interrupted" : `${n} operations were interrupted`}
      onDismiss={() => runtime?.dismissInterrupted()}
      actions={
        canUndo ? (
          <Button size="s" variant="secondary" onPress={() => runtime?.undoInterrupted()}>
            Undo Partial Changes
          </Button>
        ) : undefined
      }
    >
      {snap.interrupted.map((j) => j.description).join(" · ")}
    </Banner>
  );
}

function ActivityList({ snap }: { snap: Snapshot }) {
  const ctx = usePluginContext();
  const name = pluginNamer(ctx);
  const undoId = undoableActivityId(snap.activity, snap.undoStack);
  if (snap.activity.length === 0) return <EmptyState icon="clock" title="No activity yet" description="Every file operation is recorded here, with who did it." />;
  return (
    <ul className="m-0 flex list-none flex-col p-2" aria-label="Activity">
      {snap.activity.map((e: OpActivityEntry) => (
        <li key={e.id} className="flex min-h-7 items-center gap-2 rounded-md px-2 hover:bg-accent/60">
          <Icon name={KIND_ICON[e.kind] ?? "file"} size={14} className="text-muted-foreground" />
          <Text size="s" truncate title={`${e.summary} (${e.source})`} className="flex-1">
            <span className={cn("font-medium", (e.state === "failed" || e.state === "cancelled") && "text-muted-foreground")}>{principalLabel(e.principal, name)}</span> · {e.summary}
          </Text>
          <Text size="xs" tone="muted" className="shrink-0 tabular-nums">
            {timeFormat.format(e.timeMs)}
          </Text>
          {e.id === undoId && (
            <Button size="s" variant="ghost" onPress={() => runtime?.undo()}>
              Undo
            </Button>
          )}
        </li>
      ))}
    </ul>
  );
}

export function TransfersPanel(_: ViewProps) {
  const snap = useSnapshot();
  if (!snap) return null;
  const active = activeJobs(snap.transfers).length;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <Tabs
        aria-label="Transfers"
        variant="line"
        className="h-full"
        selectedKey={snap.tab}
        onSelectionChange={(id) => runtime?.store.setTab(id as PanelTab)}
        items={[
          { id: "transfers", title: active ? `Transfers (${active})` : "Transfers", icon: "download", content: <TransfersList snap={snap} /> },
          { id: "activity", title: "Activity", icon: "clock", content: <ActivityList snap={snap} /> },
        ]}
      />
    </div>
  );
}

export function TransfersStatus(_: ViewProps) {
  const snap = useSnapshot();
  if (!snap) return null;
  const jobs = activeJobs(snap.transfers);
  const waiting = jobs.filter((j) => attentionKey(j) !== null).length;
  const failed = snap.transfers.jobs.filter((e) => e.job.state === "failed").length;
  const p = overallProgress(jobs);
  let label: string;
  if (waiting) label = `${waiting} waiting for you`;
  else if (jobs.length) label = `${jobs.length} ${jobs.length === 1 ? "transfer" : "transfers"}${p !== undefined ? ` · ${Math.round(p * 100)}%` : ""}`;
  else if (failed) label = `${failed} failed`;
  else label = "";
  return (
    <button
      type="button"
      className={cn(
        "inline-flex items-center gap-1 rounded-sm px-1 whitespace-nowrap tabular-nums hover:bg-accent hover:text-foreground",
        waiting ? "text-warning" : failed && !jobs.length ? "text-destructive" : undefined,
      )}
      title={jobs.length ? "Show transfers" : "Show transfers and activity"}
      onClick={() => runtime?.showPanel(jobs.length || failed || waiting ? "transfers" : undefined)}
    >
      {jobs.length && !waiting ? <Spinner size="s" label="Transfers running" /> : <Icon name={waiting ? "warning" : failed ? "error" : "clock"} size={12} />}
      {label && <span>{label}</span>}
    </button>
  );
}
