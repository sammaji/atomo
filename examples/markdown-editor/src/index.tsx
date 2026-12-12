// Markdown Editor: an example sandboxed plugin. "Open in Markdown Editor"
// (context menu of a Markdown file, or the palette) opens the selected file in
// a tab of its own, with write access for as long as the tab is open.

import { basename, definePlugin } from "@atomo/sdk";
import { EditorTab } from "./EditorTab";
import { isMarkdownName } from "./links";
import { EDITOR_TAB, OPEN_COMMAND } from "./settings";

/** Opening more files at once than this is more likely a stray Select All. */
const MAX_FILES = 10;

export default definePlugin({
  activate(ctx) {
    // `selection:write`: run by the user, the command receives the selected
    // files and may hand that access on to the tabs it opens.
    ctx.commands.register(OPEN_COMMAND, async (_args, invocation) => {
      const uris = invocation.resources.slice(0, MAX_FILES);
      if (uris.length === 0) {
        ctx.ui.notify({ kind: "info", message: "Select a Markdown file first", detail: "Then choose Open in Markdown Editor from its context menu or the palette." });
        return;
      }
      const other = uris.filter((u) => !isMarkdownName(basename(u)));
      if (other.length > 0) {
        const ok = await ctx.ui.confirm({
          title: other.length === 1 ? `Open ${basename(other[0]!)} as Markdown?` : `Open ${other.length} files as Markdown?`,
          message: "They don't have a Markdown extension. They are opened as text and saved as UTF-8.",
          confirmLabel: "Open",
        });
        if (!ok) return;
      }
      for (const uri of uris) {
        ctx.workbench.openTab({ view: EDITOR_TAB, title: basename(uri) || uri, resource: { uri, access: "write" } });
      }
    });
    ctx.views.register(EDITOR_TAB, EditorTab);
  },
});
