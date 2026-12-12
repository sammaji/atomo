// atomo.permissions: the trusted consent UI. Privileged.
//
// - In-context prompts: the broker emits `broker.promptRequested` when a
//   plugin asks for something its manifest declared as optional; this host
//   dialog (never plugin UI: sandboxes cannot draw over host overlays) answers
//   `broker.respond {promptId, decision: once|always|deny}`. Closing it denies.
//   A prompt that times out in the kernel (`broker.promptResolved`) closes.
// - Install and update consent: plugins held until their permissions are
//   reviewed (`broker.pending`, `broker.consentRequired`) get a summary
//   generated from the manifest, with the tier badge, the diff for updates
//   that ask for more, and "Needs no permissions" as a positive signal;
//   `broker.consent {plugin, decision: allow|deny}`. "Later" leaves the
//   plugin waiting: the sidebar's Extensions group and the status bar keep
//   showing it until the user decides.
// - While any plugin waits, the status bar shows how many (status.tsx).

import { definePlugin, type KernelEvent, type PluginContext } from "@atomo/sdk";
import { ConsentView, PromptView } from "./dialogs";
import { DialogQueue, type Item, type PermissionSummary, type PromptRequest } from "./model";
import { PendingStatus } from "./status";

function start(ctx: PluginContext): void {
  let closeCurrent: (() => void) | null = null;
  const later = new Set<string>();
  const queue = new DialogQueue((item: Item) => {
    if (item.kind === "prompt") {
      const prompt = item.prompt;
      // Settled once: by the user, or by the kernel resolving the prompt (timeout).
      let settled = false;
      const answer = (decision: "once" | "always" | "deny") => {
        if (settled) return;
        settled = true;
        void ctx.kernel.call("broker.respond", { promptId: prompt.promptId, decision }).catch(() => {
          // Already answered or timed out: nothing to do.
        });
        queue.done();
      };
      const handle = ctx.ui.openOverlay(PromptView, { prompt, homeUri: ctx.env.homeUri, answer }, { label: "Permission request" });
      closeCurrent = () => {
        settled = true;
        handle.close();
      };
    } else {
      const summary = item.summary;
      const handle = ctx.ui.openOverlay(
        ConsentView,
        {
          summary,
          decide: async (d: "allow" | "deny" | "later") => {
            try {
              if (d === "later") later.add(summary.plugin);
              else await ctx.kernel.call("broker.consent", { plugin: summary.plugin, decision: d });
            } catch (e) {
              ctx.ui.notify({ kind: "error", message: `Could not update ${summary.displayName}`, detail: e instanceof Error ? e.message : String(e) });
            } finally {
              queue.done();
            }
          },
        },
        { label: "Plugin permissions" },
      );
      closeCurrent = () => handle.close();
    }
  });

  const loadPending = async (only?: string, force = false) => {
    try {
      const pending = await ctx.kernel.call<{ prompts: PromptRequest[]; consents: PermissionSummary[] }>("broker.pending", {});
      for (const prompt of pending.prompts) queue.push({ kind: "prompt", prompt });
      for (const summary of pending.consents) {
        if (only && summary.plugin !== only) continue;
        if (!force && later.has(summary.plugin)) continue;
        queue.push({ kind: "consent", summary });
      }
    } catch (e) {
      ctx.log.warn("broker.pending failed", e);
    }
  };

  ctx.track(
    ctx.events.subscribe(["broker.promptRequested", "broker.promptResolved", "broker.consentRequired"], (event: KernelEvent) => {
      if (event.topic === "broker.promptRequested") {
        queue.push({ kind: "prompt", prompt: event.payload as PromptRequest });
      } else if (event.topic === "broker.promptResolved") {
        const id = (event.payload as { promptId?: string }).promptId ?? "";
        if (queue.drop(id)) {
          closeCurrent?.();
          queue.done();
        }
      } else {
        void loadPending();
      }
    }),
  );

  ctx.views.register("atomo.permissions.pending", PendingStatus);

  ctx.commands.register<{ plugin?: unknown } | undefined>(
    "atomo.permissions.review",
    async (args) => {
      await loadPending(typeof args?.plugin === "string" ? args.plugin : undefined, true);
      if (!queue.showing) ctx.ui.notify({ kind: "success", message: "No plugin is waiting for permission review." });
    },
    { resources: "none" },
  );

  void loadPending();
}

export default definePlugin({
  activate(ctx) {
    start(ctx);
  },
});
