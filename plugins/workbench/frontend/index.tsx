// atomo.workbench, frontend half: the workbench model as the service
// `atomo.workbench/model@1`, and the window, tab and navigation commands.

import { definePlugin } from "@atomo/sdk";
import { registerCommands } from "./commands";
import { WorkbenchModel } from "./model";

let model: WorkbenchModel | null = null;

export default definePlugin({
  async activate(ctx) {
    model = new WorkbenchModel(ctx);
    ctx.services.provide("atomo.workbench/model@1", model);
    registerCommands(ctx, model);
    // Restore the session before first paint; the listing streams in afterwards.
    await model.start();
  },
  deactivate() {
    model?.dispose();
    model = null;
  },
});
