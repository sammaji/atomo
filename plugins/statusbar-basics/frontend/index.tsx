// atomo.statusbar-basics: item count, selection and loading state. Each item
// subscribes to exactly the slice it shows, so status
// updates never re-render the list.

import {
  definePlugin,
  formatSize,
  selectionCount,
  useActivePane,
  useListing,
  useSelection,
  type ListingState,
  type PaneApi,
} from "@atomo/sdk";
import { Spinner } from "@atomo/ui";

const ITEM = "inline-flex items-center gap-1 whitespace-nowrap tabular-nums";

const counts = (s: ListingState) => ({ total: s.total, loaded: s.loaded, loading: s.status === "loading" });
const status = (s: ListingState) => ({ status: s.status, error: s.error });
const total = (s: ListingState) => s.total;

const n = (v: number) => v.toLocaleString();

function Items() {
  const pane = useActivePane();
  const c = useListing(pane?.listing, counts);
  if (!c) return null;
  return (
    <span className={ITEM}>
      {n(c.total)} {c.total === 1 ? "item" : "items"}
      {c.loading && c.loaded !== c.total && <span className="text-muted-foreground/70"> ({n(c.loaded)} loaded)</span>}
    </span>
  );
}

function selectedSize(pane: PaneApi, count: number): number | null {
  const rows = pane.selectedRows();
  if (rows.length !== count) return null; // "select all" over pages not loaded yet
  let size = 0;
  let files = 0;
  for (const r of rows) {
    if (r.kind === "file") {
      size += r.size;
      files++;
    }
  }
  return files > 0 ? size : null;
}

function Selection() {
  const pane = useActivePane();
  const sel = useSelection();
  const t = useListing(pane?.listing, total) ?? 0;
  if (!pane || !sel) return null;
  const count = selectionCount(sel, t);
  if (count === 0) return null;
  const size = selectedSize(pane, count);
  return (
    <span className={ITEM}>
      {n(count)} selected
      {size !== null && <span className="text-muted-foreground/70"> · {formatSize(size)}</span>}
    </span>
  );
}

function Loading() {
  const pane = useActivePane();
  const s = useListing(pane?.listing, status);
  if (!s) return null;
  if (s.status === "error") {
    return (
      <span className={`${ITEM} max-w-[40ch] truncate text-destructive`} title={s.error ?? undefined}>
        {s.error ?? "Could not list this folder"}
      </span>
    );
  }
  if (s.status !== "loading") return null;
  return (
    <span className={ITEM}>
      <Spinner size="s" label="Loading" /> Loading…
    </span>
  );
}


export default definePlugin({
  activate(ctx) {
    ctx.views.register("atomo.statusbar-basics.items", Items);
    ctx.views.register("atomo.statusbar-basics.selection", Selection);
    ctx.views.register("atomo.statusbar-basics.loading", Loading);
  },
});
