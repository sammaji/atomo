// atomo.view-list: the details view as an `atomo.workbench/locationViews`
// contribution. The shell activates this plugin the first time a location is
// shown in list mode (`onLocationView:atomo.view-list`).

import { definePlugin } from "@atomo/sdk";
import { ListView } from "./ListView";
import "./styles.css";

export default definePlugin({
  activate(ctx) {
    ctx.locationViews.register("atomo.view-list", ListView);
  },
});
