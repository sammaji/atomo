// Actions from preview chrome. Open and Reveal are backend commands of
// `atomo.os` that need a user gesture: they run from a click in trusted
// chrome, so the host passes `source: "pointer"`. A risky open (a program, a
// script) is refused until the user confirms, as in the workbench's open.

import { AtomoError, basename, type PluginContext } from "@atomo/sdk";

export const PREVIEW_TAB = "atomo.preview.tab";

/** What a preview tab keeps in its state. */
export interface PreviewTabState {
  uri: string;
}

export function isPreviewTabState(v: unknown): v is PreviewTabState {
  return !!v && typeof v === "object" && typeof (v as { uri?: unknown }).uri === "string" && (v as PreviewTabState).uri.length > 0;
}

/** Show `uri` in its own Preview tab (or bring the open one forward). */
export function openInTab(ctx: PluginContext, uri: string): void {
  const state: PreviewTabState = { uri };
  ctx.workbench.openTab({ view: PREVIEW_TAB, title: basename(uri) || uri, state });
}

export async function openExternally(ctx: PluginContext, uri: string): Promise<void> {
  const args: { confirmExecute?: boolean } = {};
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      await ctx.commands.execute("atomo.os.open", args, { source: "pointer", resources: [uri], reportErrors: false });
      return;
    } catch (e) {
      if (e instanceof AtomoError && e.code === "wouldExecute" && !args.confirmExecute) {
        const ok = await ctx.ui.confirm({ title: "Run a program?", message: `${e.message}. Only continue if you trust it.`, confirmLabel: "Run", destructive: true });
        if (!ok) return;
        args.confirmExecute = true;
        continue;
      }
      report(ctx, "Could not open the item", e);
      return;
    }
  }
}

export async function revealInOs(ctx: PluginContext, uri: string): Promise<void> {
  try {
    await ctx.commands.execute("atomo.os.reveal", undefined, { source: "pointer", resources: [uri], reportErrors: false });
  } catch (e) {
    report(ctx, "Could not reveal the item", e);
  }
}

export async function openWith(ctx: PluginContext, uri: string, app: string): Promise<void> {
  try {
    await ctx.commands.execute("atomo.os.openWith", { app }, { source: "pointer", resources: [uri], reportErrors: false });
  } catch (e) {
    report(ctx, "Could not open the item", e);
  }
}

function report(ctx: PluginContext, message: string, e: unknown) {
  if (e instanceof AtomoError && e.code === "not_found" && /atomo\.os/.test(e.message)) {
    ctx.ui.notify({ kind: "warning", message: "Opening files is not available", detail: "The OS integration plugin (atomo.os) is not installed or enabled." });
    return;
  }
  ctx.ui.notify({ kind: "error", message, detail: e instanceof Error ? e.message : String(e) });
}

/** Only local files can be handed to the OS. */
export function isLocal(uri: string): boolean {
  return uri.startsWith("file:");
}
