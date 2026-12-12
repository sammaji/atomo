// atomo.preview-image: the `atomo.preview-image` previewer, code-split from
// this activation stub.

import { lazy } from "react";
import { definePlugin } from "@atomo/sdk";

const ImagePreview = lazy(() => import("./ImagePreview"));

export default definePlugin({
  activate(ctx) {
    ctx.views.register("atomo.preview-image", ImagePreview);
  },
});
