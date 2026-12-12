# Disk Usage (example)

`example.disk-analyzer` shows what takes up the space in a folder, like GNOME's Disk Usage
Analyzer (Baobab). It is an example and is not shipped with Atomo. It shows how a
**sandboxed** frontend plugin can:

- open its own **tab on a resource**: the folder you run it in. The tab keeps read access to
  that folder while it is open, and nothing else.
- scan with **`ctx.vfs.diskUsage`**, with progress, cancel and rescan.
- draw a **ring chart** (`Sunburst`) or **treemap** (`Treemap`) from `@atomo/ui`, zoom in and
  out, and keep the chart, a breadcrumb, a table and a details card in sync.
- save **per-tab state** (the chart type) and read **settings** once at activation.
- ask for **write access** only in a separate command, and use it to move items to the Trash
  through `atomo.ops.trash`.
- add **rows to the sidebar** (`atomo.workbench/sidebarItems`): "Disk Analyzer" with "This
  Folder" and "Home Folder", which run the same command on the folder you are in or on your
  home folder (`"resource": "location"` / `"home"`).

## Using it

| Command | Where | Access |
|---|---|---|
| Analyze Disk Usage | folder background menu, toolbar (pie chart button), palette, sidebar (Extensions → Disk Analyzer → This Folder) | `location:read`: the folder you are in |
| Analyze Disk Usage, on your home folder | sidebar (Extensions → Disk Analyzer → Home Folder) | `location:read`: your home folder (the row hands it to the command) |
| Analyze Disk Usage of Selected Folder | item menu when one folder is selected, palette | `selection:read`: that folder |
| Analyze Disk Usage and Clean Up | folder background menu, palette | `location:write`: the folder you are in |

The tab shows:

- **Toolbar**: Rescan, Cancel (while scanning), Ring Chart / Treemap, Zoom Out, and the total
  size, item count and scan time (live progress while scanning).
- **Breadcrumb** from the scanned folder to the one the chart is zoomed into. Click a crumb to
  zoom out to it.
- **Chart**. Click to select. Click a folder to zoom in. Click the center (ring chart) or the
  top band (treemap), or press Backspace, to zoom out. Double click a folder to zoom in.
- **Contents**: the zoomed folder's children by size, with share of the folder, a bar and item
  counts. Selecting a row selects it in the chart. Double click or Enter zooms into a folder.
  When you select something deeper in the chart, the row that contains it is highlighted.
- **Selection card**: size, share of its folder and of the total, item count, and actions:
  Zoom In, Reveal in Atomo (`ctx.workbench.reveal`), Open Folder for an `(other)` group, and
  Move to Trash in a clean-up tab.
- **Insights**:
  - Summary.
  - Caches and build output: folders whose names are in the "Cache folders" setting
    (`node_modules`, `target`, `build`, `dist`, `.cache`, `DerivedData`, `__pycache__`, …),
    with their total. A match isn't searched further, so nested `node_modules` count once.
  - Largest folders. A folder that is almost entirely one subfolder (95 % or more) is
    listed as that subfolder, so a chain like `a`, `a/b`, `a/b/c` doesn't fill the list.
  - Largest files.
  - Space by file type: images, video, audio, documents, archives, code and other.

  Click a row to show that item in the chart.

## Settings

| Setting | Default | |
|---|---|---|
| Maximum depth | 6 | Folder levels the scan breaks down (1–32). Deeper folders still count toward their parents. |
| Chart | Ring chart | The chart new tabs start with. Each tab remembers the chart you pick. |
| Minimum fraction | 0.002 | Items smaller than this fraction of their folder are grouped as `(other)`. |
| Cache folders | see above | Folder names counted as caches. Case-insensitive, and `*` matches anything. |

Saving settings reloads the plugin, and open tabs scan again with the new values.

## Permissions

The manifest requests no standing permissions. Each command gets access only to the folder it
runs on, and only when you run it (from a menu, the toolbar, a key or the palette):

- `location:read` / `selection:read`: read the folder. The tab keeps this access until it is
  closed.
- `location:write` (clean-up only): change files in the folder. The clean-up tab keeps this
  access, so it can move items in that folder to the Trash. Every move asks for confirmation
  first, and you can restore items from the Trash.

Access isn't saved with the session. After a restart the tab shows a bar that runs the
command again on the same folder ("Allow Access" / "Allow Editing"), and until then the tab
shows "No access".

## Build and load

```sh
pnpm install
pnpm --dir examples/disk-analyzer build        # → frontend/index.js (one self-contained file)
pnpm --dir examples/disk-analyzer typecheck
pnpm --dir examples/disk-analyzer test

pnpm --dir packages/shell build && cargo build --release -p atomo-app --features custom-protocol
./target/release/atomo --dev-plugins examples/disk-analyzer   # or --dev-plugins examples
```

The app watches `atomo-plugin.json` and `frontend/index.js` and reloads the plugin when they
change. To rebuild on every save, run the bundler with `--dev` from a file watcher.

## Code

| File | What |
|---|---|
| `src/index.tsx` | Activation: commands, the two tab types (read and clean-up), settings |
| `src/UsageTab.tsx` | The tab: toolbar, breadcrumb, chart, contents table, selection card |
| `src/InsightsPanel.tsx` | The Insights panel |
| `src/scan.ts` | One scan per tab: progress, cancel, the latest result |
| `src/tree.ts` | Scan tree → index, chart data (with a node budget), removing a trashed node |
| `src/zoom.ts` | Focus and selection: zoom in/out, breadcrumb, table ↔ chart sync |
| `src/insights.ts` | Largest folders and files, categories, cache detection, what wasn't itemized |
| `src/format.ts`, `src/settings.ts` | Labels, text bars, settings and tab state |
| `src/*.test.ts(x)` | Unit tests, plus a render test of the tab in a Remote DOM root with a fake `ctx` |

## Limitations

- **Approximate by design.** `vfs.diskUsage` lists entries down to the depth limit and groups
  small children as `(other)`. The file-type breakdown classifies only the files it lists, by
  file name extension. The rest is shown as "Not itemized": `(other)` groups, folders past
  the depth limit, and folders' own entries. Lower "Minimum fraction" or raise "Maximum depth"
  to list more.
- **No free-space figure.** The plugin API has no disk capacity or free-space call, so the
  tab only shows the space used under the folder.
- **Sizes** are what the scan reports: space allocated on disk for local folders (hard links
  count once), and file sizes elsewhere. Decimal units (1 KB = 1000 bytes), as elsewhere in
  Atomo.
- **Unreadable items** (no permission, or deleted during the scan) aren't in the totals. A
  banner says how many there were.
- **Move to Trash** updates the chart right away by removing the item. The move itself runs as
  an Atomo operation (it appears in Activity). Rescan to check the result. Read-only tabs
  only offer Reveal in Atomo.
- **Large trees.** The chart gets at most 20,000 nodes, the shallow levels first, and deeper
  ones are left out of the drawing but still counted in their parents' sizes. The ring chart
  draws 4 levels below the folder it is zoomed into, and the treemap draws 3.
- Bars in the tables are text (table cells hold text in a sandbox).
