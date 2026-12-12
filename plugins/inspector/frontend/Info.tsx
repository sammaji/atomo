// The Info section: the selected item's properties, a summary of a
// multi-selection, or the current folder when nothing is selected.

import { useCallback, useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import {
  displayUri,
  formatSize,
  selectionCount,
  useActivePane,
  useListing,
  usePluginContext,
  useSelection,
  type PaneApi,
  type PluginContext,
  type TypeInfo,
  type VfsEntry,
} from "@atomo/sdk";
import { Button, Icon, IconButton, PropertyList, Skeleton, Text } from "@atomo/ui";
import { copyText, openItem, revealItem } from "./actions";
import type { DimensionCache } from "./dimensions";
import { kindsText, summarize } from "./summary";

/** Rows read for a multi-selection summary. */
const SUMMARY_ROWS = 10_000;

interface Details {
  entry: VfsEntry;
  type: TypeInfo | null;
  path: string | null;
}

/** stat + type + native path of one URI, after `delayMs` (the selection may still be moving). */
function useDetails(ctx: PluginContext, uri: string | null, delayMs = 60): { details: Details | null; error: string | null } {
  const [state, setState] = useState<{ uri: string | null; details: Details | null; error: string | null }>({ uri: null, details: null, error: null });
  useEffect(() => {
    if (!uri) return;
    let live = true;
    const timer = setTimeout(async () => {
      try {
        const entry = await ctx.kernel.call<VfsEntry>("vfs.stat", { uri });
        const [types, paths] = await Promise.all([
          ctx.kernel.call<TypeInfo[]>("types.detect", { items: [{ name: entry.name, isDir: entry.kind === "directory" || entry.linkToDir }] }).catch(() => []),
          uri.startsWith("file:") ? ctx.kernel.call<Array<string | null>>("os.paths", { uris: [uri] }).catch(() => []) : Promise.resolve([]),
        ]);
        if (live) setState({ uri, details: { entry, type: types[0] ?? null, path: paths[0] ?? null }, error: null });
      } catch (e) {
        if (live) setState({ uri, details: null, error: e instanceof Error ? e.message : String(e) });
      }
    }, delayMs);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [ctx, uri, delayMs]);
  return state.uri === uri ? state : { details: null, error: null };
}

const date = (ms: number) => (ms > 0 ? new Date(ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) : null);

function bytes(n: number): string {
  return n >= 1000 ? `${formatSize(n)} (${n.toLocaleString()} bytes)` : formatSize(n);
}

function Header({ ctx, name, kind, subtitle }: { ctx: PluginContext; name: string; kind: VfsEntry["kind"]; subtitle?: string | null }) {
  const icon = ctx.icons.forEntry(name, kind);
  return (
    <div className="flex min-w-0 items-center gap-3">
      <div className="flex size-11 shrink-0 items-center justify-center rounded-lg bg-muted">
        <Icon name={icon.icon} size={26} color={icon.color ? `var(${icon.color})` : undefined} />
      </div>
      <div className="flex min-w-0 flex-col">
        <Text weight="semibold" className="[overflow-wrap:anywhere]" title={name}>
          {name}
        </Text>
        {subtitle && (
          <Text size="s" tone="muted">
            {subtitle}
          </Text>
        )}
      </div>
    </div>
  );
}

function PathValue({ ctx, path }: { ctx: PluginContext; path: string }) {
  return (
    <span className="inline-flex min-w-0 items-start gap-0.5">
      <span className="pt-0.5 font-mono text-2xs [overflow-wrap:anywhere]">{path}</span>
      <IconButton icon="copy" size="s" label="Copy path" onPress={() => void copyText(ctx, path)} />
    </span>
  );
}

function ItemProperties({ ctx, uri, details, dims, extra }: { ctx: PluginContext; uri: string; details: Details; dims: DimensionCache; extra?: Array<{ id: string; label: ReactNode; value: ReactNode }> }) {
  const { entry, type, path } = details;
  const subscribe = useCallback((cb: () => void) => dims.subscribe(cb), [dims]);
  const d = useSyncExternalStore(subscribe, () => dims.get(entry.uri) ?? dims.get(uri));
  const isDir = entry.kind === "directory" || entry.linkToDir;
  const items: Array<{ id: string; label: ReactNode; value: ReactNode }> = [];
  items.push({ id: "kind", label: "Kind", value: type?.description ?? (isDir ? "Folder" : entry.kind) });
  if (!isDir) items.push({ id: "size", label: "Size", value: bytes(entry.size) });
  if (d) items.push({ id: "dims", label: "Dimensions", value: `${d.width.toLocaleString()} × ${d.height.toLocaleString()}` });
  if (extra) items.push(...extra);
  const created = date(entry.created);
  const modified = date(entry.modified);
  if (created) items.push({ id: "created", label: "Created", value: created });
  if (modified) items.push({ id: "modified", label: "Modified", value: modified });
  if (entry.symlinkTarget) items.push({ id: "target", label: "Points to", value: entry.symlinkTarget });
  const flags = [entry.hidden && "Hidden", entry.readonly && "Read-only", entry.executable && !isDir && "Executable", entry.placeholder && "In the cloud"].filter(Boolean).join(", ");
  if (flags) items.push({ id: "flags", label: "Attributes", value: flags });
  items.push({ id: "where", label: "Where", value: <PathValue ctx={ctx} path={path ?? displayUri(entry.uri)} /> });
  return <PropertyList items={items} />;
}

function Actions({ ctx, uri }: { ctx: PluginContext; uri: string }) {
  if (!uri.startsWith("file:")) return null;
  return (
    <div className="flex gap-2">
      <Button size="s" icon="external" onPress={() => void openItem(ctx, uri)}>
        Open
      </Button>
      <Button size="s" variant="ghost" onPress={() => void revealItem(ctx, uri)}>
        Reveal
      </Button>
    </div>
  );
}

function Single({ ctx, pane, dims }: { ctx: PluginContext; pane: PaneApi; dims: DimensionCache }) {
  const selection = useSelection();
  const [uri, setUri] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    ctx.workbench
      .resolveSelection()
      .then((u) => live && setUri(u[0] ?? null))
      .catch(() => live && setUri(null));
    return () => {
      live = false;
    };
  }, [ctx, pane, selection]);
  const { details, error } = useDetails(ctx, uri);
  if (error) return <Text tone="muted">{error}</Text>;
  if (!uri || !details) return <Skeleton className="h-11 w-full" />;
  return (
    <>
      <Header ctx={ctx} name={details.entry.name} kind={details.entry.linkToDir ? "directory" : details.entry.kind} subtitle={details.type?.description} />
      <ItemProperties ctx={ctx} uri={uri} details={details} dims={dims} />
      <Actions ctx={ctx} uri={uri} />
    </>
  );
}

function Multi({ pane, count }: { pane: PaneApi; count: number }) {
  const selection = useSelection();
  const version = useListing(pane.listing, (s) => s.generation);
  const [summary, setSummary] = useState(() => summarize(pane.selectedRows(SUMMARY_ROWS), count));
  // Recomputed when the selection or listing changes; cheap for 10k rows, deferred off the click.
  useEffect(() => {
    const t = setTimeout(() => setSummary(summarize(pane.selectedRows(SUMMARY_ROWS), count)), 30);
    return () => clearTimeout(t);
  }, [pane, selection, count, version]);
  const partial = summary.known < summary.count;
  const items = [
    { id: "kinds", label: "Kinds", value: kindsText(summary.kinds) || "—" },
    {
      id: "size",
      label: "Size",
      value: `${partial ? "At least " : ""}${bytes(summary.bytes)}${summary.folders ? ` (+ ${summary.folders.toLocaleString()} ${summary.folders === 1 ? "folder" : "folders"})` : ""}`,
    },
    { id: "files", label: "Files", value: summary.files.toLocaleString() },
    { id: "folders", label: "Folders", value: summary.folders.toLocaleString() },
  ];
  return (
    <>
      <div className="flex min-w-0 items-center gap-3">
        <div className="flex size-11 shrink-0 items-center justify-center rounded-lg bg-primary/10 text-primary">
          <Icon name="copy" size={24} />
        </div>
        <div className="flex min-w-0 flex-col">
          <Text weight="semibold">{summary.count.toLocaleString()} items selected</Text>
          {partial && (
            <Text size="s" tone="muted">
              Summary of the first {summary.known.toLocaleString()}
            </Text>
          )}
        </div>
      </div>
      <PropertyList items={items} />
    </>
  );
}

function CurrentFolder({ ctx, pane, dims }: { ctx: PluginContext; pane: PaneApi; dims: DimensionCache }) {
  const listing = useListing(pane.listing, (s) => ({ uri: s.uri, total: s.total, status: s.status }));
  const uri = listing?.uri || pane.tab().uri;
  const { details } = useDetails(ctx, uri, 0);
  const itemCount = listing?.status === "complete" ? `${listing.total.toLocaleString()} ${listing.total === 1 ? "item" : "items"}` : "Counting…";
  if (!details) {
    return <Header ctx={ctx} name={displayUri(uri)} kind="directory" subtitle={itemCount} />;
  }
  return (
    <>
      <Header ctx={ctx} name={details.entry.name || displayUri(uri)} kind="directory" subtitle={itemCount} />
      <ItemProperties ctx={ctx} uri={uri} details={details} dims={dims} />
    </>
  );
}

export function Info({ dims }: { dims: DimensionCache }) {
  const ctx = usePluginContext();
  const pane = useActivePane();
  const selection = useSelection();
  const total = useListing(pane?.listing, (s) => s.total) ?? 0;
  const count = selection ? selectionCount(selection, total) : 0;
  if (!pane) return null;
  return (
    <section className="flex flex-col gap-4 p-4" aria-label="Info" data-focus-part="inspector">
      {count === 0 ? <CurrentFolder ctx={ctx} pane={pane} dims={dims} /> : count === 1 ? <Single ctx={ctx} pane={pane} dims={dims} /> : <Multi pane={pane} count={count} />}
    </section>
  );
}
