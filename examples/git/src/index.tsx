// A lazygit-style Git UI in a tab. "Open in Git UI" (palette, context menus,
// the sidebar's Extensions group) opens a tab on a folder; the tab keeps
// access to that folder and runs git there through the exec API.

import { definePlugin, type PluginContext } from "@atomo/sdk";
import { resolveOpenTarget } from "./open";
import { DEFAULT_SETTINGS, type GitSession, type GitSettings, type Panel } from "./session";
import { GitTab } from "./ui/GitTab";
import { basename } from "./ui/format";
import { activeSession, configure, pruneSessions } from "./ui/sessions";

const ID = "example.git";
const TAB = `${ID}.tab`;

function readSettings(ctx: PluginContext): GitSettings {
  const get = <T,>(key: keyof GitSettings, valid: (v: unknown) => v is T): T => {
    const v = ctx.settings.get(`${ID}.${key}`);
    return valid(v) ? v : (DEFAULT_SETTINGS[key] as T);
  };
  const isBool = (v: unknown): v is boolean => typeof v === "boolean";
  const isCount = (min: number, max: number) => (v: unknown): v is number => typeof v === "number" && Number.isInteger(v) && v >= min && v <= max;
  return {
    diffMode: get("diffMode", (v): v is "unified" | "split" => v === "unified" || v === "split"),
    commitsPerPage: get("commitsPerPage", isCount(10, 2000)),
    confirmDestructive: get("confirmDestructive", isBool),
    showUntracked: get("showUntracked", isBool),
    fileTree: get("fileTree", isBool),
    maxDiffLines: get("maxDiffLines", isCount(200, 200_000)),
    networkTimeoutSeconds: get("networkTimeoutSeconds", isCount(10, 600)),
  };
}

/** Commit from a dialog, starting from what is in the tab's message box. */
async function commitDialog(ctx: PluginContext, session: GitSession) {
  const { summary, body, amend } = session.state.message;
  const value = await ctx.ui.showForm<{ summary: string; body?: string; amend?: boolean }>(
    {
      type: "object",
      required: ["summary"],
      properties: {
        summary: { type: "string", title: "Summary", minLength: 1 },
        body: { type: "string", title: "Description" },
        amend: { type: "boolean", title: "Amend the last commit" },
      },
    },
    { title: "Commit", submitLabel: "Commit", value: { summary, body, amend } },
  );
  if (!value) return;
  session.setMessage({ summary: value.summary, body: value.body ?? "", amend: value.amend ?? false });
  await session.commit();
}

export default definePlugin({
  activate(ctx) {
    configure(readSettings(ctx));
    ctx.views.register(TAB, GitTab);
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
      const name = decodeURIComponent(basename(target.folder.replace(/\/+$/, ""))) || "Git";
      ctx.workbench.openTab({ view: TAB, title: name, icon: "git-branch", resource: { uri: target.folder, access: "write" } });
    });

    // Keyboard commands act on the Git tab in front (their keybindings only apply there).
    const onActive = (id: string, run: (s: GitSession) => unknown) =>
      ctx.commands.register(`${ID}.${id}`, () => {
        const session = activeSession(ctx);
        if (!session) return ctx.ui.notify({ kind: "info", message: "Open a Git tab first (“Open in Git UI” on a folder)." });
        return run(session);
      });
    onActive("refresh", (s) => s.refresh());
    onActive("toggleStage", (s) => s.toggleSelected());
    onActive("stageAll", (s) => s.stageAll());
    onActive("unstageAll", (s) => s.unstageAll());
    onActive("commit", (s) => s.commit());
    onActive("commitDialog", (s) => commitDialog(ctx, s));
    onActive("fetch", (s) => s.fetch());
    onActive("pull", (s) => s.pull());
    onActive("push", (s) => s.push());
    onActive("stash", (s) => s.stashPush());
    onActive("newBranch", (s) => s.createBranch());
    const panels: Panel[] = ["files", "branches", "commits", "stash"];
    panels.forEach((p, i) => onActive(`panel${i + 1}`, (s) => s.setPanel(p)));
  },
});
