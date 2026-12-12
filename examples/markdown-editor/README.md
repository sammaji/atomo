# Markdown Editor (example plugin)

`example.markdown-editor` edits a Markdown file in a tab of its own: the source on one side and a
live preview on the other. It is an example and is not shipped with Atomo. It shows how to write:

- a **sandboxed frontend** that opens a **plugin tab on a resource**. "Open in Markdown Editor"
  declares `access: ["selection:read", "selection:write"]`. When the user runs it, the command
  receives the selected file and opens a tab with `resource: { uri, access: "write" }`. The tab
  can then read and write that one file for as long as it is open, and nothing else.
- **saving without losing anyone's changes**: `ctx.vfs.write(uri, text, { expectVersion })`, and
  a choice when the file changed on disk since it was loaded.
- **state that outlives the tab**: the view mode and the preview width are kept with the session
  (`ctx.workbench.updateTab`). Unsaved text is kept in `ctx.storage`.
- **plugin settings** on its own Settings page.

## What it does

- **Open.** Right-click a `.md`, `.markdown`, `.mdown`, `.mkd` or `.mdx` file and choose **Open
  in Markdown Editor**. The command is also in the palette (category *Markdown*), where it opens
  the selected files (up to 10). Files without a Markdown extension are opened after a
  confirmation. Opening a file that already has a tab brings that tab forward.
- **Views.** **Edit** (source only), **Split** (source and preview, with a divider you can
  drag) and **Preview** (reading). Each tab remembers its view. New tabs use the *Default view*
  setting.
- **Formatting.** Bold, italic, heading, link, bulleted list, code and quote. They act on the
  selection, and pressing one again removes the format. Headings cycle `#` → `##` → `###` →
  none. Code on a multi-line selection makes a fenced block. Line formats (heading, list, quote)
  apply to every selected line. You can undo a format with ⌘Z like typing.
- **Counts.** The toolbar shows words and characters. Markup symbols are not counted as words,
  each Chinese or Japanese character is, and line breaks are not counted as characters.
- **Saving.** Use **Save** or ⌘S. The tab title shows `●` while there are unsaved changes, and
  a badge says *Unsaved*, *Saving…* or *Changed on disk*. If the file changed on disk since it
  was loaded, a picker offers:
  - **Reload from Disk**: discard your edits.
  - **Overwrite**: replace the file with your version.
  - **Keep Editing**: a banner keeps offering both choices, and the next save asks again.
- **Autosave** (off by default). It saves after a few seconds without typing. It never resolves
  a conflict on its own: it flags it and waits for you.
- **Links in the preview.** Links never navigate by themselves; the plugin decides what to do:
  - `http(s)://` and `mailto:` links: a dialog shows the address so you can copy it. A
    sandboxed plugin can't open a browser or write to the clipboard.
  - Links to other Markdown files (`notes.md`, `../todo.md`): the file is shown in its folder.
    The tab can only access its own file, so open the other one from there.
  - Other relative files are shown in their folder, and folders open in a new tab.
  - `#heading` links: the preview can't scroll to a heading, so a notice says so.
  - Anything else (`ftp:`, `file:`, `javascript:` …) is refused.

## Unsaved changes and closing a tab

Plugin tabs can't stop themselves from being closed, so there is no "Save changes?" prompt.
Instead, the plugin keeps unsaved text as a **draft** in its own storage
(`ctx.storage`, key `draft:<uri>`). It writes the draft shortly after each change and when the
tab goes away, and deletes it once the text is saved or matches the file again. Drafts over
2 MiB are not kept.

When the file is opened again:

- If the file is unchanged since the draft was made, the draft is restored into the editor and
  a banner offers **Discard Them**.
- If the file changed on disk since, a banner offers **Restore** or **Discard**. Restoring puts
  the draft in the editor; nothing is written until you save.

## Restored tabs

File access is never saved with the session. After a restart, the tab comes back without
access to its file:

- The shell shows **Allow Editing** above the tab. It runs "Open in Markdown Editor" on the
  file again (a user gesture), and the tab regains access and loads the file.
- The tab itself shows a **Reopen to edit** state with **Show in Folder**. If the file can be
  read anyway, or a draft was kept, it shows a read-only preview of it.

## Settings

| Setting | Default | |
|---|---|---|
| `example.markdown-editor.defaultView` | `split` | View of a newly opened file: `split`, `edit` or `preview` |
| `example.markdown-editor.wrap` | `true` | Soft-wrap long lines |
| `example.markdown-editor.lineNumbers` | `true` | Line numbers in the source |
| `example.markdown-editor.autosave` | `false` | Save automatically |
| `example.markdown-editor.autosaveDelay` | `2` | Seconds without typing before an autosave (1–300) |

Saving the Settings page reloads the plugin. Open tabs keep their text: unsaved text comes back
from the draft.

## Permissions

None. The plugin declares no standing permissions (no `fs.read`, `net` or `exec`). It can
access only the file selected when you run "Open in Markdown Editor", and only while that file's
tab is open.

## Layout

| Path | What |
|---|---|
| `atomo-plugin.json` | Manifest: the command (with its `access`), the tab type, the context-menu item, settings |
| `src/index.tsx` | Activation: the command that opens tabs, the tab's view |
| `src/EditorTab.tsx` | The tab: toolbar, editor, preview, banners, loading/saving/drafts wiring, links |
| `src/session.ts` | The document state (reducer), dirty tracking, drafts, the save and conflict flow over injected I/O |
| `src/format.ts` | Formatting buttons as text changes |
| `src/links.ts` | Classifying and resolving preview links |
| `src/stats.ts` | Word and character counts |
| `src/settings.ts` | IDs, settings and the tab's saved state, read defensively |

## Build and load

```sh
pnpm install
pnpm --dir examples/markdown-editor build       # → frontend/index.js (one self-contained ESM file)
pnpm --dir examples/markdown-editor typecheck
pnpm --dir examples/markdown-editor test        # vitest: formats, stats, links, settings, dirty/draft/conflict flow

pnpm --dir packages/shell build && cargo build --release -p atomo-app --features custom-protocol
./target/release/atomo --dev-plugins examples/markdown-editor   # or --dev-plugins examples
```

The app reloads the plugin when `frontend/index.js` or the manifest changes. Run the build
again (or a watcher of your choice) after editing `src/`.

## Platform features it relies on

This example needed three small, generic additions to the platform:

- **`CodeEditor` `edit` and `onSelectionChange`** (`@atomo/ui`, also over the sandbox
  boundary). The editor reports its selection after the text it refers to. `edit: { id, from, to,
  insert, expect?, anchor?, head? }` asks the editor to make a change itself, so the cursor,
  focus and undo history work as with typing. It is applied once per `id` and dropped if the
  text at `from..to` is no longer `expect`. The formatting buttons are built on these.
- **`selection.extensions`**, a context key with the selected files' extensions. The context
  menu item uses it to appear only on Markdown files.
- **Icons** `bold`, `italic`, `heading` and `quote`.

## Limitations

- **No scroll sync** between the source and the preview. Neither component reports or accepts
  a scroll position.
- **No font size setting.** The editor and preview use the app's sizes and expose no font size.
- **Images** show as their alt text. The `Markdown` component never loads images, local or
  remote. Raw HTML is shown as text.
- **Preview mode unmounts the editor.** `Split` can collapse only one side, so Preview renders
  the preview alone. Switching to Preview and back keeps the text, but the editor's undo history
  and cursor start fresh. Edit ⇄ Split keeps them.
- **No "Open With" entry.** Atomo's openers (`atomo.os/openers`) launch native applications, not
  plugin commands. The editor is reached through the context menu and the palette.
- **Changes on disk are noticed when you save**, not while you edit: the tab doesn't watch the
  file.
- **Web links can't be opened** from the sandbox, and the clipboard isn't available, so the
  address is shown for copying.
- **Text only.** UTF-8 files up to 8 MiB (the `readText` limit); other encodings fail to open
  with an error.
- **Formatting is quick, not perfect Markdown.** Bold and italic wrap the selection as-is, even
  across lines. List toggling recognises `-`, `*`, `+` and numbered items but adds `- `.
