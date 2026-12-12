// atomo.preview-pdf: the `atomo.preview-pdf` previewer, code-split.

import { lazy } from "react";
import { definePlugin } from "@atomo/sdk";

const PdfPreview = lazy(() => import("./PdfPreview"));

export default definePlugin({
  activate(ctx) {
    ctx.views.register("atomo.preview-pdf", PdfPreview);
  },
});
