// atomo.view-grid: the icon view as an `atomo.workbench/locationViews`
// contribution, activated on first use (`onLocationView:atomo.view-grid`).

import { definePlugin } from "@atomo/sdk";
import { GridView } from "./GridView";
import "./styles.css";

export default definePlugin({
  activate(ctx) {
    ctx.locationViews.register("atomo.view-grid", GridView);
  },
});
