// Open / Reveal / Open With from the inspector: `atomo.os` backend commands
// that need a user gesture; the inspector is trusted chrome acting on
// a click, so it passes `source: "pointer"`.

import { AtomoError, type PluginContext } from "@atomo/sdk";

async function run(ctx: PluginContext, id: string, args: Record<string, unknown>, uri: string): Promise<void> {
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      await ctx.commands.execute(id, args, { source: "pointer", resources: [uri], reportErrors: false });
      return;
    } catch (e) {
      if (e instanceof AtomoError && e.code === "wouldExecute" && !args.confirmExecute) {
        const ok = await ctx.ui.confirm({ title: "Run a program?", message: `${e.message}. Only continue if you trust it.`, confirmLabel: "Run", destructive: true });
        if (!ok) return;
        args = { ...args, confirmExecute: true };
        continue;
      }
      ctx.ui.notify({ kind: "error", message: id === "atomo.os.reveal" ? "Could not reveal the item" : "Could not open the item", detail: e instanceof Error ? e.message : String(e) });
      return;
    }
  }
}

export const openItem = (ctx: PluginContext, uri: string) => run(ctx, "atomo.os.open", {}, uri);
export const revealItem = (ctx: PluginContext, uri: string) => run(ctx, "atomo.os.reveal", {}, uri);
export const openItemWith = (ctx: PluginContext, uri: string, app: string) => run(ctx, "atomo.os.openWith", { app }, uri);

export async function copyText(ctx: PluginContext, text: string, what = "Path"): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    ctx.ui.notify({ kind: "success", message: `${what} copied`, timeoutMs: 2000 });
  } catch (e) {
    ctx.ui.notify({ kind: "error", message: `Could not copy the ${what.toLowerCase()}`, detail: String(e) });
  }
}
