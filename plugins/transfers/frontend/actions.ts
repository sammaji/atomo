// The user-facing file commands that need UI around the backend ones
// (`atomo.ops.*`, `atomo.os.*`): inline rename, new folder/file then rename,
// paste into the current location, permanent delete behind a confirmation
// with plan totals, Open With, Open in Terminal for the current folder.
// Each re-executes the backend command from the same user gesture.

import {
  AtomoError,
  formatSize,
  type HookVeto,
  type IndexOfResult,
  type Invocation,
  type InvocationSource,
  type OpCommandResult,
  type OpJob,
  type OsOpener,
  type PaneApi,
  type PluginContext,
  type Row,
} from "@atomo/sdk";
import { invalidNameReason, opErrorText } from "./errors";
import { itemName } from "./model";
import { renameSelection, renameTarget } from "./names";

/** The gesture to forward, or undefined to act as this plugin (a plugin called us). */
export const gestureOf = (inv: Invocation): InvocationSource | undefined => (inv.source === "plugin" ? undefined : inv.source);

export function pluginNamer(ctx: PluginContext): (id: string) => string {
  return (id) => ctx.registry.snapshot().plugins.find((p) => p.id === id)?.displayName || id;
}

function isVeto(v: unknown): v is HookVeto {
  return !!v && typeof v === "object" && typeof (v as HookVeto).plugin === "string" && typeof (v as HookVeto).reason === "string";
}

/** Show an operation error as a toast, with veto attribution. */
export async function reportOpError(ctx: PluginContext, e: unknown, opts: { name?: string; title?: string } = {}): Promise<void> {
  const err = e instanceof AtomoError ? e : new AtomoError("internal", String(e));
  let veto: HookVeto | undefined;
  if (err.code === "vetoed") {
    if (isVeto(err.data)) veto = err.data;
    else {
      const jobId = (err.data as { jobId?: unknown } | undefined)?.jobId;
      if (typeof jobId === "string") veto = (await ctx.kernel.call<OpJob>("jobs.get", { jobId }).catch(() => null))?.veto;
    }
  }
  const text = opErrorText(err.code, err.message, { name: opts.name, veto, pluginName: pluginNamer(ctx) });
  if (!text.show) return;
  ctx.ui.notify({ kind: "error", message: opts.title ? `${opts.title}: ${text.message}` : text.message, detail: text.detail });
}

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/**
 * Select the entry `name` in a pane once the listing shows it (the VFS change
 * reaches the listing shortly after the operation). Uses `listing.indexOf`.
 */
export async function selectByName(ctx: PluginContext, pane: PaneApi, name: string, timeoutMs = 3000): Promise<{ index: number; row: Row } | null> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const st = pane.listing.getState();
    if (st.listingId !== null) {
      const r = await ctx.kernel.call<IndexOfResult>("listing.indexOf", { listingId: st.listingId, name }).catch(() => null);
      if (r && r.index !== null && r.generation === pane.listing.getState().generation) {
        const [row] = await pane.listing.rows(r.index, r.index + 1);
        if (row && row.name === name) {
          pane.select({ type: "click", index: r.index, row });
          pane.viewHandle()?.focusIndex(r.index);
          return { index: r.index, row };
        }
      }
    }
    const left = deadline - Date.now();
    if (left <= 0) return null;
    await Promise.race([pane.listing.nextReset(), sleep(Math.min(left, 500))]);
  }
}

export class FileActions {
  constructor(private readonly ctx: PluginContext) {}

  private pane(): PaneApi {
    const p = this.ctx.workbench.activePane();
    if (!p) throw new AtomoError("unavailable", "no active pane");
    return p;
  }

  private exec<T>(id: string, args: unknown, source: InvocationSource | undefined, resources: string[]): Promise<T> {
    return this.ctx.commands.execute<T>(id, args, { source, resources, reportErrors: false });
  }

  /** Inline rename of the single selected item (F2 / Enter on macOS). */
  async rename(inv: Invocation): Promise<void> {
    const pane = this.pane();
    const rows = pane.selectedRows(2);
    if (rows.length !== 1) return;
    const row = rows[0]!;
    const uri = pane.rowUri(row) ?? inv.resources[0];
    if (!uri) return;
    await this.editAndRename(pane, row, uri, gestureOf(inv));
  }

  /** Show the name field (or a dialog), then rename. */
  async editAndRename(pane: PaneApi, row: Row, uri: string, source: InvocationSource | undefined): Promise<string | null> {
    const index = pane.listing.indexOfId(row.id) ?? pane.tab().selection.focusIndex;
    const selection = renameSelection(row.name, row.kind === "directory");
    const handle = pane.viewHandle();
    const typed = handle?.editName
      ? await handle.editName(index, { value: row.name, selection })
      : await this.ctx.ui.prompt({ title: `Rename “${row.name}”`, value: row.name, selection });
    pane.focus();
    const name = renameTarget(row.name, typed);
    if (name === null) return null;
    return this.renameUri(pane, uri, name, source);
  }

  async renameUri(pane: PaneApi, uri: string, name: string, source: InvocationSource | undefined): Promise<string | null> {
    if (invalidNameReason(name, this.ctx.env.platform)) {
      await reportOpError(this.ctx, new AtomoError("invalidName", ""), { name });
      return null;
    }
    try {
      // Plan first: a taken name is an error here (Finder), not a conflict dialog.
      const dry = await this.exec<OpCommandResult | null>("atomo.ops.rename", { newName: name, dryRun: true }, source, [uri]);
      if (dry?.plan?.conflicts.some((c) => c.kind === "exists")) {
        await reportOpError(this.ctx, new AtomoError("alreadyExists", ""), { name });
        return null;
      }
      const res = await this.exec<OpCommandResult | null>("atomo.ops.rename", { newName: name }, source, [uri]);
      const finalName = res?.uri ? itemName(res.uri) : name;
      if (res?.state === "completed") await selectByName(this.ctx, pane, finalName);
      return finalName;
    } catch (e) {
      await reportOpError(this.ctx, e, { name });
      return null;
    }
  }

  /** Create, select, and start renaming (Finder's New Folder). */
  async newFolder(inv: Invocation): Promise<void> {
    const pane = this.pane();
    const source = gestureOf(inv);
    try {
      const res = await this.exec<OpCommandResult | null>("atomo.ops.newFolder", { parent: pane.tab().uri }, source, []);
      if (res?.uri) await this.selectAndRename(pane, res.uri, source);
    } catch (e) {
      await reportOpError(this.ctx, e, { title: "Couldn’t create the folder" });
    }
  }

  async newFile(args: { template?: string }, inv: Invocation): Promise<void> {
    const pane = this.pane();
    const source = gestureOf(inv);
    let template = args.template;
    if (template === undefined) {
      const items = [
        { id: "", label: "Empty File" },
        ...this.ctx.registry
          .contributions<Array<{ id: string; label: string; name: string; icon?: string }>>("atomo.ops/templates")
          .flatMap((c) => (Array.isArray(c.value) ? c.value : []))
          .map((t) => ({ id: t.id, label: t.label, description: t.name, icon: t.icon })),
      ];
      const picked = await this.ctx.ui.quickPick(items, { title: "New File", placeholder: "Choose a template" });
      if (!picked) return;
      template = picked.id;
    }
    try {
      const res = await this.exec<OpCommandResult | null>(
        "atomo.ops.newFile",
        { parent: pane.tab().uri, ...(template ? { template } : {}) },
        source,
        [],
      );
      if (res?.uri) await this.selectAndRename(pane, res.uri, source);
    } catch (e) {
      await reportOpError(this.ctx, e, { title: "Couldn’t create the file" });
    }
  }

  private async selectAndRename(pane: PaneApi, uri: string, source: InvocationSource | undefined) {
    const hit = await selectByName(this.ctx, pane, itemName(uri));
    if (hit) await this.editAndRename(pane, hit.row, uri, source);
  }

  /** Paste into the current location (Finder: not into a selected folder). Returns the job ID. */
  async paste(inv: Invocation): Promise<string | undefined> {
    const pane = this.pane();
    try {
      const res = await this.exec<OpCommandResult | null>("atomo.ops.paste", { target: pane.tab().uri }, gestureOf(inv), []);
      return res?.jobId;
    } catch (e) {
      await reportOpError(this.ctx, e, { title: "Couldn’t paste" });
      return undefined;
    }
  }

  /** Always confirmed, with the totals of a dry-run plan; then `confirmed: true`. */
  async deletePermanently(inv: Invocation): Promise<void> {
    const resources = inv.resources;
    if (resources.length === 0) return;
    const source = gestureOf(inv);
    try {
      const dry = await this.exec<OpCommandResult | null>("atomo.ops.deletePermanently", { confirmed: true, dryRun: true }, source, resources);
      const plan = dry?.plan;
      const items = plan ? plan.destructive.items : resources.length;
      const bytes = plan?.destructive.bytes ?? 0;
      const what = resources.length === 1 ? `“${itemName(resources[0]!)}”` : `${resources.length} items`;
      const totals = `${items.toLocaleString()}${plan?.truncated ? "+" : ""} ${items === 1 ? "item" : "items"}${bytes > 0 ? `, ${formatSize(bytes)}` : ""}`;
      const ok = await this.ctx.ui.confirm({
        title: `Delete ${what} permanently?`,
        message: `${totals} will be deleted immediately, without going to the Trash. You can’t undo this action.`,
        confirmLabel: "Delete Permanently",
        destructive: true,
      });
      if (!ok) return;
      await this.exec("atomo.ops.deletePermanently", { confirmed: true }, source, resources);
    } catch (e) {
      await reportOpError(this.ctx, e, { title: "Couldn’t delete" });
    }
  }

  /** Quick pick over `os.openers` (menus are static, so no dynamic submenu). */
  async openWith(inv: Invocation): Promise<void> {
    const uris = inv.resources;
    if (uris.length === 0) return;
    const source = gestureOf(inv);
    const openers = this.ctx.kernel.call<OsOpener[]>("os.openers", { uris }).catch((): OsOpener[] => []);
    const picked = await this.ctx.ui.quickPick(
      openers.then((list) => list.map((o) => ({ id: o.id, label: o.label, description: o.isDefault ? "Default" : o.associated ? "Your choice" : undefined, icon: o.icon }))),
      { title: "Open With", placeholder: "Choose an application" },
    );
    if (!picked) return;
    const args: { app: string; confirmMany?: boolean } = { app: picked.id };
    for (let attempt = 0; attempt < 2; attempt++) {
      try {
        await this.exec("atomo.os.openWith", args, source, uris);
        return;
      } catch (e) {
        if (e instanceof AtomoError && e.code === "tooMany" && !args.confirmMany) {
          const ok = await this.ctx.ui.confirm({ title: `Open ${uris.length} items with ${picked.label}?`, confirmLabel: "Open All" });
          if (!ok) return;
          args.confirmMany = true;
          continue;
        }
        this.ctx.ui.notify({ kind: "error", message: `Couldn’t open with ${picked.label}`, detail: e instanceof Error ? e.message : String(e) });
        return;
      }
    }
  }

  async openTerminalHere(inv: Invocation): Promise<void> {
    const location = this.pane().tab().uri;
    try {
      await this.exec("atomo.os.openTerminal", {}, gestureOf(inv), [location]);
    } catch (e) {
      this.ctx.ui.notify({ kind: "error", message: "Couldn’t open a terminal", detail: e instanceof Error ? e.message : String(e) });
    }
  }
}
