// atomo.preview-markdown: the `atomo.preview-markdown` previewer, code-split.
// Rendered in-realm as host elements by `@atomo/ui`'s Markdown, whose parser
// drops raw HTML, rather than as HTML in a sandboxed iframe.

import { lazy } from "react";
import { definePlugin } from "@atomo/sdk";

const MarkdownPreview = lazy(() => import("./MarkdownPreview"));

export default definePlugin({
  activate(ctx) {
    ctx.views.register("atomo.preview-markdown", MarkdownPreview);
  },
});
