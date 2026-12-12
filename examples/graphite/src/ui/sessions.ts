// One session per open Graphite tab, kept outside React so the keyboard
// commands can act on the tab in front.

import { parseLocationInput, type PluginContext } from "@atomo/sdk";
import { createLimiter, type Exec, type ReadFile } from "../gt/repo";
import { DEFAULT_SETTINGS, GraphiteSession, type GraphiteSettings, type SessionUi } from "../session";

const sessions = new Map<string, { uri: string; session: GraphiteSession }>();
let settings: GraphiteSettings = DEFAULT_SETTINGS;
// The exec API runs a few programs per plugin at a time and refuses more;
// all tabs share this plugin's allowance.
const limit = createLimiter(3);

export function currentSettings(): GraphiteSettings {
  return settings;
}

export function configure(next: GraphiteSettings) {
  settings = next;
  sessions.clear();
}

function uiFor(ctx: PluginContext): SessionUi {
  return {
    confirm: (o) => ctx.ui.confirm(o),
    prompt: (o) => ctx.ui.prompt(o),
    pick: async (title, items) => (await ctx.ui.quickPick(items, { title, placeholder: "Branch" }))?.id,
    notify: (o) => ctx.ui.notify(o),
    progress: (title, task) => ctx.ui.withProgress({ title, cancellable: true }, (p) => task(p.signal)),
  };
}

/** gt and git in `folder` (the tab's granted folder: the exec API only runs programs in folders the plugin may read). */
function execIn(ctx: PluginContext, folder: string): Exec {
  return (program, args, options = {}) => limit(() => ctx.exec.run(program, args, { cwd: folder, ...options }));
}

/** Files through the VFS, so only inside folders the plugin was given. */
function readFileWith(ctx: PluginContext): ReadFile {
  return async (path) => (await ctx.vfs.readText(parseLocationInput(path, "file:///")!)).text;
}

export function sessionFor(ctx: PluginContext, tabId: string, uri: string): GraphiteSession {
  const existing = sessions.get(tabId);
  if (existing?.uri === uri) return existing.session;
  const session = new GraphiteSession(execIn(ctx, uri), readFileWith(ctx), uiFor(ctx), settings);
  sessions.set(tabId, { uri, session });
  return session;
}

/** The session of the Graphite tab in front, if one is. */
export function activeSession(ctx: PluginContext): GraphiteSession | null {
  return sessions.get(ctx.workbench.getState().activeTabId)?.session ?? null;
}

/** Forget sessions of closed tabs. */
export function pruneSessions(openTabIds: ReadonlySet<string>) {
  for (const id of sessions.keys()) if (!openTabIds.has(id)) sessions.delete(id);
}
