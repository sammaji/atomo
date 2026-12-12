// Stacked branches and pull requests with the Graphite CLI in a tab. "Open in
// Graphite" (palette, context menus) opens a tab on a folder; the tab keeps
// access to that folder and runs gt and git there through the exec API.

import { definePlugin, type PluginContext } from "@atomo/sdk";
import { resolveOpenTarget } from "./open";
import { DEFAULT_SETTINGS, type GraphiteSession, type GraphiteSettings } from "./session";
import { createDialog, modifyDialog, submitDialog, syncDialog } from "./ui/dialogs";
import { basename } from "./ui/format";
import { GraphiteTab } from "./ui/GraphiteTab";
import { activeSession, configure, pruneSessions } from "./ui/sessions";

const ID = "example.graphite";
const TAB = `${ID}.tab`;

function readSettings(ctx: PluginContext): GraphiteSettings {
  const get = <T,>(key: keyof GraphiteSettings, valid: (v: unknown) => v is T): T => {
    const v = ctx.settings.get(`${ID}.${key}`);
    return valid(v) ? v : (DEFAULT_SETTINGS[key] as T);
  };
  const isCount = (min: number, max: number) => (v: unknown): v is number => typeof v === "number" && Number.isInteger(v) && v >= min && v <= max;
  return {
    confirmDestructive: get("confirmDestructive", (v): v is boolean => typeof v === "boolean"),
    maxDiffLines: get("maxDiffLines", isCount(200, 200_000)),
    networkTimeoutSeconds: get("networkTimeoutSeconds", isCount(10, 900)),
  };
}

export default definePlugin({
  activate(ctx) {
    configure(readSettings(ctx));
    ctx.views.register(TAB, GraphiteTab);
    ctx.track(
      ctx.workbench.onDidChange((state) => {
        pruneSessions(new Set(state.tabs.map((t) => t.id)));
      }),
    );

    // Run by the user, the command receives the selected folder or the folder
    // they are in (its `selection:*` and `location:*` access); the tab keeps
    // read/write access to it while it is open.
    ctx.commands.register(`${ID}.open`, async (_args, invocation) => {
      const target = await resolveOpenTarget(invocation.resources, (uri) => ctx.vfs.stat(uri));
      if (!target.ok) return ctx.ui.notify({ kind: "warning", message: target.message });
      const name = decodeURIComponent(basename(target.folder)) || "Graphite";
      ctx.workbench.openTab({ view: TAB, title: name, icon: "git-merge", resource: { uri: target.folder, access: "write" } });
    });

    // Keyboard commands act on the Graphite tab in front (their keybindings only apply there).
    const onActive = (id: string, run: (s: GraphiteSession) => unknown) =>
      ctx.commands.register(`${ID}.${id}`, () => {
        const session = activeSession(ctx);
        if (!session) return ctx.ui.notify({ kind: "info", message: "Open a Graphite tab first (“Open in Graphite” on a folder)." });
        return run(session);
      });
    onActive("refresh", (s) => s.refresh());
    onActive("create", (s) => createDialog(ctx, s));
    onActive("modify", (s) => modifyDialog(ctx, s));
    onActive("submit", (s) => submitDialog(ctx, s));
    onActive("sync", (s) => syncDialog(ctx, s));
    onActive("restack", (s) => s.restack());
    onActive("up", (s) => s.up());
    onActive("down", (s) => s.down());
    onActive("undo", (s) => s.undo());
  },
});
