// atomo.inspector: inspector sections for the selection. The
// inspector itself is the layout's `inspector` slot; every section is an
// `atomo.workbench/views` contribution there, so other plugins add sections
// the same way (`{ "id": "acme.git.history", "slot": "inspector", "order": 50,
// "when": "selection.count == 1" }` + `ctx.views.register`), and users move,
// order or hide them with `workbench.slots`. Built-in order: Preview
// (`atomo.preview.pane`, 10), Info (20), Open With (80).

import { definePlugin } from "@atomo/sdk";
import { DimensionCache, type Dimensions } from "./dimensions";
import { Info } from "./Info";
import { OpenWith } from "./OpenWith";

export default definePlugin({
  activate(ctx) {
    const dims = new DimensionCache();
    ctx.events.subscribe(["preview-image.dimensions"], (e) => {
      const p = e.payload as (Dimensions & { uri?: string }) | null;
      if (p?.uri) dims.set(p.uri, p);
    });
    ctx.views.register("atomo.inspector.info", () => <Info dims={dims} />);
    ctx.views.register("atomo.inspector.openWith", OpenWith);
  },
});
