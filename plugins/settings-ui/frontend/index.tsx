// atomo.settings-ui: the Settings tab, generated from every plugin's setting
// schemas. Privileged: it saves any plugin's settings.

import { definePlugin } from "@atomo/sdk";
import { SettingsView } from "./SettingsView";

const TAB = "atomo.settings-ui.settings";

export default definePlugin({
  activate(ctx) {
    ctx.views.register(TAB, SettingsView);
    ctx.commands.register<{ page?: unknown }>(
      "atomo.settings-ui.show",
      (args) => {
        const page = typeof args?.page === "string" ? args.page : undefined;
        const id = ctx.workbench.openTab({ view: TAB });
        if (id && page) ctx.workbench.updateTab(id, { state: { page } });
      },
      { resources: "none" },
    );
  },
});
