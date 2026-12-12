// Opening files. Containers the VFS can browse (archives) open as folders: `vfs.containerFor` names their root
// (`zip:file:///…!/`). Everything else goes to the OS (`atomo.os.open`, a
// backend command). The OS plugin refuses risky opens until the user
// confirms: it fails with `tooMany` or `wouldExecute`, and the shell
// asks, then re-invokes from the same user gesture with `confirmMany` /
// `confirmExecute`.

import { AtomoError, type InvocationSource, type PluginContext } from "@atomo/sdk";

export async function openWithOs(ctx: PluginContext, uris: string[], source: InvocationSource | undefined): Promise<void> {
  const args: { confirmMany?: boolean; confirmExecute?: boolean } = {};
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      await ctx.commands.execute("atomo.os.open", args, { source, resources: uris, reportErrors: false });
      return;
    } catch (e) {
      if (!(e instanceof AtomoError)) {
        ctx.ui.notify({ kind: "error", message: "Could not open", detail: String(e) });
        return;
      }
      if (e.code === "not_found") {
        ctx.ui.notify({ kind: "warning", message: "Opening files is not available", detail: "The OS integration plugin (atomo.os) is not installed or enabled." });
        return;
      }
      if (e.code === "tooMany" && !args.confirmMany) {
        const ok = await ctx.ui.confirm({ title: `Open ${uris.length} items?`, message: "Each item opens in its default application.", confirmLabel: "Open All" });
        if (!ok) return;
        args.confirmMany = true;
        continue;
      }
      if (e.code === "wouldExecute" && !args.confirmExecute) {
        const ok = await ctx.ui.confirm({
          title: "Run a program?",
          message: `${e.message[0]?.toUpperCase() ?? ""}${e.message.slice(1)}. Only continue if you trust it.`,
          confirmLabel: "Run",
          destructive: true,
        });
        if (!ok) return;
        args.confirmExecute = true;
        continue;
      }
      ctx.ui.notify({ kind: "error", message: uris.length === 1 ? "Could not open the item" : `Could not open ${uris.length} items`, detail: e.message });
      return;
    }
  }
}

/** At most this many `vfs.containerFor` lookups run at once. */
const CONTAINER_LOOKUPS = 16;

/**
 * Split files into those that open as folders (their container roots, in
 * order) and those that go to the OS. A failed lookup falls back to the OS.
 */
export async function resolveContainers(ctx: PluginContext, uris: string[]): Promise<{ containers: string[]; external: string[] }> {
  const roots: (string | null)[] = new Array(uris.length).fill(null);
  let next = 0;
  const worker = async () => {
    while (next < uris.length) {
      const i = next++;
      try {
        const r = await ctx.kernel.call<{ uri: string | null }>("vfs.containerFor", { uri: uris[i] });
        roots[i] = r?.uri ?? null;
      } catch {
        roots[i] = null;
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(CONTAINER_LOOKUPS, uris.length) }, worker));
  const containers: string[] = [];
  const external: string[] = [];
  uris.forEach((u, i) => (roots[i] ? containers.push(roots[i]!) : external.push(u)));
  return { containers, external };
}
