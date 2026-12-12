// One session per open Git tab, kept outside React so the keyboard commands
// can act on the tab in front.

import type { PluginContext } from "@atomo/sdk";
import { createLimiter, type GitExec } from "../git/repo";
import { DEFAULT_SETTINGS, GitSession, type GitSettings, type SessionUi } from "../session";

const sessions = new Map<string, { uri: string; session: GitSession }>();
let settings: GitSettings = DEFAULT_SETTINGS;
// The exec API runs a few programs per plugin at a time and refuses more;
// all tabs share this plugin's allowance.
const limit = createLimiter(3);

export function configure(next: GitSettings) {
  settings = next;
  sessions.clear();
}

function uiFor(ctx: PluginContext): SessionUi {
  return {
    confirm: (o) => ctx.ui.confirm(o),
    prompt: (o) => ctx.ui.prompt(o),
    notify: (o) => ctx.ui.notify(o),
    progress: (title, task) => ctx.ui.withProgress({ title, cancellable: true }, (p) => task(p.signal)),
  };
}

/** Git in `folder` (the tab's granted folder: the exec API only runs programs in folders the plugin may read). */
function execIn(ctx: PluginContext, folder: string): GitExec {
  return (args, options = {}) => limit(() => ctx.exec.run("git", args, { cwd: folder, ...options }));
}

export function sessionFor(ctx: PluginContext, tabId: string, uri: string): GitSession {
  const existing = sessions.get(tabId);
  if (existing?.uri === uri) return existing.session;
  const session = new GitSession(execIn(ctx, uri), uiFor(ctx), settings);
  sessions.set(tabId, { uri, session });
  return session;
}

/** The session of the Git tab in front, if one is. */
export function activeSession(ctx: PluginContext): GitSession | null {
  return sessions.get(ctx.workbench.getState().activeTabId)?.session ?? null;
}

/** Forget sessions of closed tabs. */
export function pruneSessions(openTabIds: ReadonlySet<string>) {
  for (const id of sessions.keys()) if (!openTabIds.has(id)) sessions.delete(id);
}
