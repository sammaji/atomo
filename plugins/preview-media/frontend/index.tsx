// atomo.preview-media: the `atomo.preview-media` previewer, code-split.

import { lazy } from "react";
import { definePlugin } from "@atomo/sdk";

const MediaPreview = lazy(() => import("./MediaPreview"));

export default definePlugin({
  activate(ctx) {
    ctx.views.register("atomo.preview-media", MediaPreview);
  },
});
