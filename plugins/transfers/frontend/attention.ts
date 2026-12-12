// Jobs that wait on the user get one host dialog at a time, once per
// attention key (model.ts). A dialog whose job moved on (resolved elsewhere,
// cancelled) closes itself.

import type { OpErrorDecision, OpJob, OpResolutions, OverlayHandle, PluginContext } from "@atomo/sdk";
import { reportOpError, pluginNamer } from "./actions";
import { ConfirmationDialog, ConflictDialog, DecisionDialog } from "./dialogs";
import { attentionKey, confirmationPrompt } from "./model";
import type { TransfersStore } from "./store";

export class Attention {
  private offered = new Set<string>();
  private queue: Array<{ key: string; jobId: string }> = [];
  private open: { key: string; jobId: string; handle: OverlayHandle } | null = null;

  constructor(
    private readonly ctx: PluginContext,
    private readonly store: TransfersStore,
  ) {}

  /** Feed every job snapshot through here. */
  onJob(job: OpJob) {
    if (this.open && this.open.jobId === job.id && attentionKey(job) !== this.open.key) {
      const h = this.open.handle;
      this.open = null;
      h.close();
    }
    const key = attentionKey(job);
    if (key && !this.offered.has(key)) {
      this.offered.add(key);
      this.queue.push({ key, jobId: job.id });
    }
    this.pump();
  }

  /** Offer a job's dialog again (the panel's "Resolve…" button). */
  reopen(jobId: string) {
    const job = this.store.job(jobId);
    const key = job && attentionKey(job);
    if (!key || this.open?.key === key) return;
    this.queue = [{ key, jobId }, ...this.queue.filter((q) => q.key !== key)];
    this.pump();
  }

  private pump() {
    while (!this.open && this.queue.length) {
      const { key, jobId } = this.queue.shift()!;
      const job = this.store.job(jobId);
      if (!job || attentionKey(job) !== key) continue;
      // Set before opening: the dialog may unmount synchronously.
      this.open = { key, jobId, handle: { close() {}, dispose() {} } };
      const handle = this.show(job, key);
      if (!handle) {
        this.open = null;
        continue;
      }
      if (this.open?.key === key) this.open.handle = handle;
    }
  }

  /** The dialog unmounted (any way it closed). */
  private closed(key: string) {
    if (this.open?.key === key) {
      this.open = null;
      // Let the overlay layer settle before the next dialog takes focus.
      setTimeout(() => this.pump(), 0);
    }
  }

  private call(method: string, params: unknown, title: string) {
    this.ctx.kernel.call(method, params).catch((e: unknown) => void reportOpError(this.ctx, e, { title }));
  }

  private show(job: OpJob, key: string): OverlayHandle | null {
    const cancel = () => this.call("jobs.cancel", { jobId: job.id }, "Couldn’t stop the operation");
    const onDismissed = () => this.closed(key);
    switch (job.state) {
      case "needsResolution": {
        if (!job.planId) return null;
        const planId = job.planId;
        const onResolve = (resolutions: OpResolutions) => this.call("ops.apply", { planId, resolutions, source: "pointer" }, "Couldn’t continue");
        return this.ctx.ui.openOverlay(ConflictDialog, { job, onResolve, onCancelJob: cancel, onDismissed }, { size: "medium", label: "Conflict" });
      }
      case "needsConfirmation": {
        // jobs.confirm is shell-only; this plugin's ctx.kernel is the shell's (core tier, in-realm).
        const prompt = confirmationPrompt(job, pluginNamer(this.ctx), this.ctx.plugin.privileged);
        if (!prompt) return null;
        const onConfirm = () => this.call("jobs.confirm", { jobId: job.id }, "Couldn’t continue");
        return this.ctx.ui.openOverlay(ConfirmationDialog, { prompt, onConfirm, onCancelJob: cancel, onDismissed }, { size: "small", label: prompt.title });
      }
      case "waitingForDecision": {
        const err = job.pendingError;
        if (!err) return null;
        const onDecide = (decision: OpErrorDecision, applyToAll: boolean) =>
          this.call("jobs.resolve", { jobId: job.id, itemId: err.itemId, decision, applyToAll }, "Couldn’t continue");
        return this.ctx.ui.openOverlay(DecisionDialog, { job, onDecide, onDismissed }, { size: "small", label: "Item failed" });
      }
      default:
        return null;
    }
  }

  dispose() {
    this.open?.handle.close();
    this.open = null;
    this.queue = [];
  }
}
