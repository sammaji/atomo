// Disk Usage: a sandboxed plugin that scans a folder with `vfs.diskUsage`
// and shows it as a ring chart or treemap in its own tab.
//
// Access comes only from the user: "Analyze Disk Usage" (`location:read`)
// hands it the folder the user is in, the selection variant
// (`selection:read`) a selected folder, and the tab keeps read access to
// that folder while it is open. "Analyze and Clean Up" asks for
// `location:write` instead, so its tab may move items to the Trash.

import { definePlugin, tabViewProps, type CommandHandler, type PluginContext, type ViewProps } from "@atomo/sdk";
import { uriName } from "./format";
import { PLUGIN, readConfig, type Config } from "./settings";
import { UsageTab } from "./UsageTab";

const USAGE_TAB = `${PLUGIN}.usage`;
const CLEANUP_TAB = `${PLUGIN}.cleanup`;

function openOn(ctx: PluginContext, view: string, access: "read" | "write"): CommandHandler {
  return (_args, invocation) => {
    const folder = invocation.resources[0];
    if (!folder) {
      ctx.ui.notify({ kind: "warning", message: "Open or select a folder first." });
      return;
    }
    ctx.workbench.openTab({ view, title: uriName(folder), resource: { uri: folder, access } });
  };
}

function tabView(config: Config, cleanup: boolean) {
  return function DiskUsageView(props: ViewProps) {
    const tab = tabViewProps(props);
    return tab ? <UsageTab tab={tab} config={config} cleanup={cleanup} /> : null;
  };
}

export default definePlugin({
  activate(ctx) {
    const config = readConfig((key) => ctx.settings.get(key));
    ctx.commands.register(`${PLUGIN}.analyze`, openOn(ctx, USAGE_TAB, "read"));
    ctx.commands.register(`${PLUGIN}.analyzeSelection`, openOn(ctx, USAGE_TAB, "read"));
    ctx.commands.register(`${PLUGIN}.analyzeAndCleanUp`, openOn(ctx, CLEANUP_TAB, "write"));
    ctx.views.register(USAGE_TAB, tabView(config, false));
    ctx.views.register(CLEANUP_TAB, tabView(config, true));
  },
});
