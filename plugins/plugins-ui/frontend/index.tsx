// atomo.plugins-ui: the Plugins tab. Every plugin with its state, tier,
// halves, dependencies, permissions, activity and contributions, with
// enable/disable. Privileged: it uses `plugins.setEnabled` and the broker's
// methods through `ctx.kernel`.

import { definePlugin } from "@atomo/sdk";
import { PluginsView } from "./PluginsView";

const TAB = "atomo.plugins-ui.plugins";

export default definePlugin({
  activate(ctx) {
    ctx.views.register(TAB, PluginsView);
    ctx.commands.register<{ plugin?: unknown }>(
      "atomo.plugins-ui.show",
      (args) => {
        const plugin = typeof args?.plugin === "string" ? args.plugin : undefined;
        const id = ctx.workbench.openTab({ view: TAB });
        if (id && plugin) ctx.workbench.updateTab(id, { state: { plugin } });
      },
      { resources: "none" },
    );
  },
});
