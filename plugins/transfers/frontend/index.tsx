// atomo.transfers: file operations as first-class UI.
// - The Transfers panel and status item: live jobs from `ops.jobUpdated`
//   with pause/resume/cancel, and the Activity log (`ops.activity`) with
//   Undo for the top of the stack.
// - Host dialogs for jobs that wait on the user: conflicts → `ops.apply`,
//   the circuit breaker / confirm-trash → `jobs.confirm` (shell only), a
//   failed item → `jobs.resolve`.
// - Toasts: trash with Undo, "Undid: …", failures with veto attribution,
//   interrupted jobs at startup.
// - Commands wrapping `atomo.ops.*` / `atomo.os.*` with UI: inline rename,
//   new folder/file then rename, paste here, delete permanently (confirmed
//   with plan totals), Open With, Open in Terminal for the current folder.

import { definePlugin, type Invocation, type OpActivityEntry, type OpInterruptedJob, type OpJob, type OpJobFinishedEvent, type OpUndoStack, type PluginContext } from "@atomo/sdk";
import { FileActions, pluginNamer, selectByName } from "./actions";
import { Attention } from "./attention";
import { opErrorText } from "./errors";
import { itemName, pastTense, principalLabel, QUICK_KINDS, undoToast } from "./model";
import { setRuntime, TransfersPanel, TransfersStatus } from "./Panel";
import { TransfersStore, type PanelTab } from "./store";

const ACTIVITY_LIMIT = 200;

function wire(ctx: PluginContext) {
  const store = new TransfersStore();
  const attention = new Attention(ctx, store);
  const actions = new FileActions(ctx);
  const name = pluginNamer(ctx);
  /** Paste jobs we started → the tab to select the results in. */
  const pastes = new Map<string, string>();
  const finished = new Map<string, OpJob>();

  const panelVisible = () => ctx.workbench.getState().parts.panel;
  const togglePanel = () => ctx.commands.execute("atomo.workbench.togglePanel").catch(() => {});
  const showPanel = (tab?: PanelTab) => {
    if (tab) store.setTab(tab);
    if (!panelVisible()) void togglePanel();
  };

  const undo = () => void ctx.commands.execute("atomo.ops.undo", undefined, { source: "pointer" }).catch(() => {});
  /** Undo a specific record, only while it is still the top of the stack. */
  const undoRecord = async (undoId: number) => {
    const stack = await ctx.kernel.call<OpUndoStack>("ops.undoStack").catch(() => null);
    if (stack?.undo[0]?.id !== undoId) {
      ctx.ui.notify({ kind: "warning", message: "This can no longer be undone from here", detail: "Later operations were undone or done since. See Activity.", actions: [{ label: "Show Activity", run: () => showPanel("activity") }] });
      return;
    }
    undo();
  };

  let activityTimer: ReturnType<typeof setTimeout> | null = null;
  const refreshActivity = () => {
    if (activityTimer) return;
    activityTimer = setTimeout(() => {
      activityTimer = null;
      void ctx.kernel.call<OpActivityEntry[]>("ops.activity", { limit: ACTIVITY_LIMIT }).then(
        (a) => store.setActivity(Array.isArray(a) ? a : []),
        () => {},
      );
    }, 150);
  };

  const selectResults = (job: OpJob) => {
    const tabId = pastes.get(job.id);
    if (!tabId) return;
    pastes.delete(job.id);
    const first = job.created?.[0];
    // Only while the tab the paste went into is still in front.
    const pane = ctx.workbench.getState().activeTabId === tabId ? ctx.workbench.activePane() : null;
    if (first && pane && job.state === "completed") void selectByName(ctx, pane, itemName(first));
  };

  const notifyFinished = (job: OpJob) => {
    if (job.state === "cancelled") return;
    const byPlugin = job.origin.principal !== "user";
    const who = byPlugin ? `${principalLabel(job.origin.principal, name)}: ` : "";
    if (job.state === "failed") {
      // Inline rename and New Folder report their own failures.
      if (QUICK_KINDS.has(job.kind) && !byPlugin) return;
      const text = opErrorText(job.failure?.code ?? "io", job.failure?.message ?? "", { veto: job.veto, pluginName: name });
      if (!text.show) return;
      ctx.ui.notify({
        kind: "error",
        message: `${who}Couldn’t finish “${job.description}”`,
        detail: text.detail ? `${text.message} ${text.detail}` : text.message,
        actions: [{ label: "Show", run: () => showPanel("transfers") }],
      });
      return;
    }
    const undone = undoToast(job);
    if (undone) {
      ctx.ui.notify({ kind: "success", message: undone, timeoutMs: 4000 });
      return;
    }
    if (job.errorCount > 0) {
      ctx.ui.notify({
        kind: "warning",
        message: `${who}${pastTense(job.description)}, ${job.errorCount} ${job.errorCount === 1 ? "item" : "items"} skipped`,
        actions: [{ label: "Show", run: () => showPanel("transfers") }],
      });
      return;
    }
    // Trash is immediate and undoable; anything a plugin did is shown with attribution.
    if (job.kind === "trash" || job.kind === "delete-permanently" || (byPlugin && !QUICK_KINDS.has(job.kind))) {
      const undoId = job.undoId;
      ctx.ui.notify({
        kind: "success",
        message: `${who}${pastTense(job.description)}`,
        timeoutMs: 6000,
        actions: job.undoable && undoId != null ? [{ label: "Undo", run: () => void undoRecord(undoId) }] : undefined,
      });
    }
  };

  const onJob = (job: OpJob) => {
    store.update(job);
    attention.onJob(job);
  };

  ctx.events.subscribe(["ops."], (e) => {
    switch (e.topic) {
      case "ops.jobUpdated":
        onJob(e.payload as OpJob);
        break;
      case "ops.completed":
      case "ops.failed": {
        const job = (e.payload as OpJobFinishedEvent).job;
        onJob(job);
        finished.set(job.id, job);
        if (finished.size > 32) finished.delete(finished.keys().next().value!);
        selectResults(job);
        notifyFinished(job);
        refreshActivity();
        break;
      }
      case "ops.undoChanged":
        store.setUndoStack(e.payload as OpUndoStack);
        refreshActivity();
        break;
    }
  });

  // Interrupted jobs (a crash mid-operation): offer to roll back.
  const dismissInterrupted = async () => {
    const jobs = store.getSnapshot().interrupted;
    store.setInterrupted([]);
    await Promise.all(jobs.map((j) => ctx.kernel.call("ops.dismissInterrupted", { jobId: j.jobId }).catch(() => {})));
  };
  const undoInterrupted = async () => {
    const target = store.getSnapshot().interrupted.find((j) => j.undoId != null);
    if (target?.undoId != null) await undoRecord(target.undoId);
    await dismissInterrupted();
  };

  const cmd = <A,>(id: string, handler: (args: A, inv: Invocation) => unknown, resources: "selection" | "none" = "selection") =>
    ctx.commands.register<A>(`atomo.transfers.${id}`, handler, { resources });
  cmd("rename", (_a, inv) => actions.rename(inv));
  cmd("newFolder", (_a, inv) => actions.newFolder(inv), "none");
  cmd("newFile", (args: { template?: string }, inv) => actions.newFile(args ?? {}, inv), "none");
  cmd(
    "paste",
    async (_a, inv) => {
      const tabId = ctx.workbench.activePane() ? ctx.workbench.getState().activeTabId : null;
      const jobId = await actions.paste(inv);
      if (!jobId || !tabId) return;
      pastes.set(jobId, tabId);
      const done = finished.get(jobId);
      if (done) selectResults(done);
    },
    "none",
  );
  cmd("deletePermanently", (_a, inv) => actions.deletePermanently(inv));
  cmd("openWith", (_a, inv) => actions.openWith(inv));
  cmd("openTerminalHere", (_a, inv) => actions.openTerminalHere(inv), "none");
  cmd("showTransfers", () => showPanel("transfers"), "none");
  cmd("showActivity", () => showPanel("activity"), "none");
  cmd("clearFinished", () => store.dispatch({ type: "clear" }), "none");

  setRuntime({
    store,
    reopen: (jobId) => attention.reopen(jobId),
    undo,
    showPanel: (tab) => {
      // The status item toggles: a second click hides the panel.
      if (panelVisible() && (!tab || store.getSnapshot().tab === tab)) void togglePanel();
      else showPanel(tab);
    },
    undoInterrupted: () => void undoInterrupted(),
    dismissInterrupted: () => void dismissInterrupted(),
  });
  ctx.views.register("atomo.transfers.panel", TransfersPanel);
  ctx.views.register("atomo.transfers.status", TransfersStatus);

  // Initial state; atomo.ops may be disabled (calls fail with not_found): stay quiet then.
  void ctx.kernel.call<OpJob[]>("jobs.list").then(
    (jobs) => {
      store.dispatch({ type: "snapshot", jobs, now: Date.now() });
      for (const j of jobs) attention.onJob(j);
    },
    () => {},
  );
  void ctx.kernel.call<OpUndoStack>("ops.undoStack").then((s) => store.setUndoStack(s), () => {});
  refreshActivity();
  void ctx.kernel.call<OpInterruptedJob[]>("ops.interrupted").then(
    (jobs) => {
      if (!jobs.length) return;
      store.setInterrupted(jobs);
      const canUndo = jobs.some((j) => j.undoId != null);
      ctx.ui.notify({
        kind: "warning",
        message: jobs.length === 1 ? `“${jobs[0]!.description}” was interrupted` : `${jobs.length} operations were interrupted`,
        detail: canUndo ? "Atomo quit before they finished. You can roll back the changes they made." : "Atomo quit before they finished.",
        timeoutMs: 0,
        actions: [
          ...(canUndo ? [{ label: "Undo Partial Changes", run: () => void undoInterrupted() }] : []),
          { label: "Dismiss", run: () => void dismissInterrupted() },
        ],
      });
    },
    () => {},
  );

  return () => {
    if (activityTimer) clearTimeout(activityTimer);
    attention.dispose();
    store.dispose();
    setRuntime(null);
  };
}

let teardown: (() => void) | null = null;

export default definePlugin({
  activate(ctx) {
    teardown = wire(ctx);
  },
  deactivate() {
    teardown?.();
    teardown = null;
  },
});
