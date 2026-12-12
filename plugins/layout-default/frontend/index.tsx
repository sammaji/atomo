// atomo.layout-default: the root layout and its toolbar components.
// Activated `onStartup` so the first paint has a layout.

import { definePlugin } from "@atomo/sdk";
import { Layout } from "./Layout";
import { FilterField, PathBar, ViewModeSwitch } from "./toolbar";

export default definePlugin({
  activate(ctx) {
    ctx.views.register("atomo.layout-default", Layout);
    ctx.views.register("atomo.layout-default.pathBar", PathBar);
    ctx.views.register("atomo.layout-default.viewMode", ViewModeSwitch);
    ctx.views.register("atomo.layout-default.filter", FilterField);
  },
});
