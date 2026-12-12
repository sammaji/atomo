// atomo.preview-text: the `atomo.preview-text` (text and code) and
// `atomo.preview-text.hex` (any file, on request) previewers, code-split from
// this activation stub.

import { lazy } from "react";
import { definePlugin } from "@atomo/sdk";

const TextPreview = lazy(() => import("./TextPreview").then((m) => ({ default: m.TextPreview })));
const HexPreview = lazy(() => import("./TextPreview").then((m) => ({ default: m.HexPreview })));

export default definePlugin({
  activate(ctx) {
    ctx.views.register("atomo.preview-text", TextPreview);
    ctx.views.register("atomo.preview-text.hex", HexPreview);
  },
});
