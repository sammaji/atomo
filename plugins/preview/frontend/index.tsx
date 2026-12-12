// atomo.preview, frontend half: the preview host. Previewers are other
// plugins' `atomo.preview/previewers` contributions whose components are
// `atomo.workbench/views` in the `atomo.preview.previewers` slot (same ID);
// the backend half ranks them and serves content as capability URLs.
//
// - `atomo.preview.quickLook` (Space in lists): the `quicklook` surface in an
//   overlay. Running it again closes it.
// - `atomo.preview.pane`: the `pane` surface as an inspector section.
// - `atomo.preview.openInTab`: the `tab` surface in a Preview tab.

import { useEffect, useState } from "react";
import { definePlugin, selectionCount, tabViewProps, useActivePane, useListing, usePluginContext, useSelection, type OverlayHandle, type ViewProps } from "@atomo/sdk";
import { EmptyState } from "@atomo/ui";
import { PREVIEW_TAB, isPreviewTabState, openInTab } from "./actions";
import { PreviewHost } from "./PreviewHost";
import { QuickLook } from "./QuickLook";

/** Selections bigger than this step through the first ones only. */
const MAX_QUICKLOOK_ITEMS = 5000;

/** The inspector's preview: the single selected item, resolved after the selection settles. */
function PanePreview() {
  const ctx = usePluginContext();
  const pane = useActivePane();
  const selection = useSelection();
  const total = useListing(pane?.listing, (s) => s.total) ?? 0;
  const [uri, setUri] = useState<string | null>(null);
  const count = selection ? selectionCount(selection, total) : 0;
  useEffect(() => {
    let live = true;
    if (!pane || count !== 1) {
      setUri(null);
      return;
    }
    ctx.workbench
      .resolveSelection()
      .then((uris) => live && setUri(uris.length === 1 ? uris[0]! : null))
      .catch(() => live && setUri(null));
    return () => {
      live = false;
    };
  }, [ctx, pane, selection, count]);
  if (!uri) return null;
  return <PreviewHost key={uri} uri={uri} surface="pane" debounceMs={120} />;
}

/** A Preview tab: one file, kept by URI in the tab's state. */
function PreviewTab(view: ViewProps) {
  const tab = tabViewProps(view);
  const state = tab?.state;
  if (!isPreviewTabState(state)) return <EmptyState icon="eye" title="Nothing to preview" description="This tab has no file." />;
  return <PreviewHost key={state.uri} uri={state.uri} surface="tab" />;
}

export default definePlugin({
  activate(ctx) {
    let current: OverlayHandle | null = null;
    ctx.commands.register("atomo.preview.quickLook", async (_args, inv) => {
      if (current) {
        current.close();
        return;
      }
      const uris = inv.resources.length ? inv.resources : await ctx.workbench.resolveSelection();
      if (uris.length === 0) return;
      const handle = ctx.ui.openOverlay(
        QuickLook,
        {
          uris: uris.slice(0, MAX_QUICKLOOK_ITEMS),
          onClosed: () => {
            if (current === handle) current = null;
          },
        },
        { size: "large", label: "Quick Look" },
      );
      current = handle;
    });
    ctx.commands.register("atomo.preview.openInTab", async (_args, inv) => {
      const [uri] = inv.resources.length ? inv.resources : await ctx.workbench.resolveSelection();
      if (uri) openInTab(ctx, uri);
    });
    ctx.views.register("atomo.preview.pane", PanePreview);
    ctx.views.register(PREVIEW_TAB, PreviewTab);
  },
});
