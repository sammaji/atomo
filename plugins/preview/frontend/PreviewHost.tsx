// The preview host: one resource on one surface (inspector pane, Quick Look,
// or a tab). It resolves the ranked previewers (`preview.resolve`), picks one
// (or the user's pick from "Preview with…"), mints a capability URL
// (`preview.open`), and renders the previewer's view through `ctx.slots.Item`,
// which activates the previewer's plugin on first use and wraps it in an
// attributed error boundary. The token is revoked (`preview.close`) when the
// resource or the previewer changes and on unmount. File content never
// reaches this realm as HTML: the previewer gets a URL, not bytes.

import { useCallback, useEffect, useMemo, useState, useSyncExternalStore, type ReactNode } from "react";
import {
  formatSize,
  PREVIEWER_SLOT,
  usePluginContext,
  type PluginContext,
  type PreviewerMatch,
  type PreviewerProps,
  type PreviewOpenResult,
  type PreviewSurface,
  type SlotItem,
  type TypeInfo,
  type VfsEntry,
} from "@atomo/sdk";
import { Button, Icon, IconButton, MenuButton, Spinner, cn } from "@atomo/ui";
import { isLocal, openExternally, openInTab, revealInOs } from "./actions";
import { choosePreviewer, type PreviewChoice } from "./select";

type Phase =
  | { k: "loading" }
  | { k: "error"; message: string }
  | { k: "folder"; entry: VfsEntry }
  | { k: "none"; entry: VfsEntry; alternatives: PreviewerMatch[] }
  | { k: "tooLarge"; entry: VfsEntry; choice: Extract<PreviewChoice, { kind: "tooLarge" }> }
  | { k: "ready"; entry: VfsEntry; choice: Extract<PreviewChoice, { kind: "render" }>; open: PreviewOpenResult };

/** Render with `key={uri}` so a new resource starts from its default previewer. */
export interface PreviewHostProps {
  uri: string;
  surface: PreviewSurface;
  /** Wait this long before resolving (the pane follows keyboard selection). */
  debounceMs?: number;
  /** Replaces the default title (icon, name, size) at the start of the header. */
  leading?: ReactNode;
  /** Extra controls at the end of the header (Quick Look: previous, next, close). */
  trailing?: ReactNode;
}

const HEIGHT: Record<PreviewSurface, string> = {
  pane: "h-64 border-b",
  quicklook: "h-[min(72vh,760px)]",
  tab: "h-full flex-1",
};

function usePreviewerItems(ctx: PluginContext): readonly SlotItem[] {
  const subscribe = useCallback(
    (cb: () => void) => {
      const d = ctx.slots.onDidChange(cb);
      return () => d.dispose();
    },
    [ctx],
  );
  return useSyncExternalStore(subscribe, () => ctx.slots.items(PREVIEWER_SLOT));
}

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

function entryOf(phase: Phase): VfsEntry | null {
  return phase.k === "loading" || phase.k === "error" ? null : phase.entry;
}

export function PreviewHost({ uri, surface, debounceMs = 0, leading, trailing }: PreviewHostProps) {
  const ctx = usePluginContext();
  const items = usePreviewerItems(ctx);
  const [chosen, setChosen] = useState<string | null>(null);
  const [phase, setPhase] = useState<Phase>({ k: "loading" });
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let cancelled = false;
    let token: string | null = null;
    setPhase({ k: "loading" });
    const run = async () => {
      const entry = await ctx.kernel.call<VfsEntry>("vfs.stat", { uri });
      if (cancelled) return;
      if (entry.kind === "directory" || entry.linkToDir) return setPhase({ k: "folder", entry });
      const matches = await ctx.kernel.call<PreviewerMatch[]>("preview.resolve", { uri });
      if (cancelled) return;
      const choice = choosePreviewer(matches, surface, (id) => items.some((i) => i.id === id), chosen);
      if (choice.kind === "none") return setPhase({ k: "none", entry, alternatives: choice.alternatives });
      if (choice.kind === "tooLarge") return setPhase({ k: "tooLarge", entry, choice });
      const open = await ctx.kernel.call<PreviewOpenResult>("preview.open", { uri });
      if (cancelled) {
        void ctx.kernel.call("preview.close", { token: open.token }).catch(() => {});
        return;
      }
      token = open.token;
      setPhase({ k: "ready", entry: open.entry, choice, open });
    };
    const timer = setTimeout(() => {
      run().catch((e: unknown) => {
        if (!cancelled) setPhase({ k: "error", message: errorText(e) });
      });
    }, debounceMs);
    return () => {
      cancelled = true;
      clearTimeout(timer);
      if (token) void ctx.kernel.call("preview.close", { token }).catch(() => {});
    };
  }, [ctx, uri, surface, chosen, items, debounceMs, attempt]);

  const current = phase.k === "ready" || phase.k === "tooLarge" ? phase.choice.match.id : null;
  const alternatives = phase.k === "ready" || phase.k === "tooLarge" ? phase.choice.alternatives : phase.k === "none" ? phase.alternatives : [];
  const entry = entryOf(phase);
  const isFile = !!entry && entry.kind !== "directory" && !entry.linkToDir;

  let body: ReactNode;
  switch (phase.k) {
    case "loading":
      body = (
        <div className="flex flex-1 items-center justify-center">
          <Spinner size="m" label="Loading preview" />
        </div>
      );
      break;
    case "error":
      body = (
        <Fallback ctx={ctx} uri={uri} entry={null} compact={surface === "pane"} title="Can’t preview this item" detail={phase.message}>
          <Button size="s" icon="refresh" onPress={() => setAttempt((n) => n + 1)}>
            Try Again
          </Button>
        </Fallback>
      );
      break;
    case "folder":
      body = <FolderSummary ctx={ctx} uri={uri} entry={phase.entry} compact={surface === "pane"} />;
      break;
    case "none":
      body = <Fallback ctx={ctx} uri={uri} entry={phase.entry} compact={surface === "pane"} title="No preview available" />;
      break;
    case "tooLarge":
      body = (
        <Fallback
          ctx={ctx}
          uri={uri}
          entry={phase.entry}
          compact={surface === "pane"}
          title="Too large to preview"
          detail={phase.choice.match.maxSize ? `${phase.choice.match.title} shows files up to ${formatSize(phase.choice.match.maxSize)}.` : undefined}
        />
      );
      break;
    case "ready":
      body = <Previewer ctx={ctx} items={items} phase={phase} surface={surface} />;
      break;
  }

  const icon = ctx.icons.forEntry(entry?.name ?? uri, entry?.kind ?? "file");
  const title = leading ?? (
    <div className="flex min-w-0 flex-1 items-center gap-2">
      <Icon name={icon.icon} size={15} color={icon.color ? `var(${icon.color})` : undefined} />
      <span className="truncate text-sm font-medium" title={uri}>
        {entry?.name ?? uri}
      </span>
      {isFile && <span className="shrink-0 text-xs text-muted-foreground tabular-nums">{formatSize(entry.size)}</span>}
    </div>
  );

  return (
    <div className={cn("relative flex min-h-0 min-w-0 flex-col bg-background", HEIGHT[surface])} data-previewer={phase.k === "ready" ? phase.choice.match.id : undefined}>
      <header className={cn("flex shrink-0 items-center gap-1 border-b px-2", surface === "pane" ? "h-8" : "h-10 px-3")}>
        {title}
        {alternatives.length > (current ? 1 : 0) && (
          <MenuButton
            label="Preview with…"
            icon="eye"
            placement="bottom end"
            items={alternatives.map((m) => ({ id: m.id, label: m.title, checked: m.id === current }))}
            onAction={(id) => setChosen(id)}
          />
        )}
        {surface !== "tab" && isFile && <IconButton icon="maximize" label="Open in Tab" size={surface === "pane" ? "s" : "m"} onPress={() => openInTab(ctx, uri)} />}
        {isLocal(uri) && isFile && <IconButton icon="external" label="Open in Default App" size={surface === "pane" ? "s" : "m"} onPress={() => void openExternally(ctx, uri)} />}
        {trailing}
      </header>
      <div className="flex min-h-0 flex-1 flex-col">{body}</div>
    </div>
  );
}

function Previewer({ ctx, items, phase, surface }: { ctx: PluginContext; items: readonly SlotItem[]; phase: Extract<Phase, { k: "ready" }>; surface: PreviewSurface }) {
  const { Item } = ctx.slots;
  const item = items.find((i) => i.id === phase.choice.match.id);
  const props = useMemo(() => {
    const p: PreviewerProps = { uri: phase.entry.uri, url: phase.open.url, entry: phase.open.entry, mime: phase.open.mime, surface, previewer: phase.choice.match.id };
    return { ...p };
  }, [phase, surface]);
  if (!item) return null;
  return (
    <div className="flex min-h-0 flex-1 flex-col *:min-h-0 *:flex-1">
      <Item key={phase.open.token} item={item} props={props} />
    </div>
  );
}

function useTypeDescription(ctx: PluginContext, entry: VfsEntry | null): string | null {
  const [type, setType] = useState<TypeInfo | null>(null);
  useEffect(() => {
    let live = true;
    if (!entry) return;
    ctx.kernel
      .call<TypeInfo[]>("types.detect", { items: [{ name: entry.name, isDir: entry.kind === "directory" }] })
      .then((t) => live && setType(t[0] ?? null))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [ctx, entry]);
  return type?.description ?? null;
}

/** Icon, metadata and Open/Reveal: no previewer, too large, or an error. */
export function Fallback({
  ctx,
  uri,
  entry,
  title,
  detail,
  compact,
  children,
}: {
  ctx: PluginContext;
  uri: string;
  entry: VfsEntry | null;
  title?: string;
  detail?: string;
  compact?: boolean;
  children?: ReactNode;
}) {
  const name = entry?.name ?? uri;
  const icon = ctx.icons.forEntry(name, entry?.kind ?? "file");
  const description = useTypeDescription(ctx, entry);
  const meta = [description, entry ? formatSize(entry.size) : null, entry?.modified ? new Date(entry.modified).toLocaleString() : null].filter(Boolean).join(" · ");
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-1.5 p-4 text-center">
      <Icon name={icon.icon} size={compact ? 56 : 88} strokeWidth={1.25} color={icon.color ? `var(${icon.color})` : undefined} />
      <div className="mt-1 max-w-full text-sm font-semibold [overflow-wrap:anywhere]">{name}</div>
      {meta && <div className="text-xs text-muted-foreground">{meta}</div>}
      {title && <div className="mt-1 text-sm font-medium">{title}</div>}
      {detail && <div className="max-w-sm text-xs text-muted-foreground [overflow-wrap:anywhere]">{detail}</div>}
      <div className="mt-2 flex gap-2">
        {children}
        {isLocal(uri) && entry && (
          <>
            <Button size="s" icon="external" onPress={() => void openExternally(ctx, uri)}>
              Open
            </Button>
            <Button size="s" variant="ghost" onPress={() => void revealInOs(ctx, uri)}>
              Reveal
            </Button>
          </>
        )}
      </div>
    </div>
  );
}

const COUNT_TIMEOUT_MS = 5000;

/** A folder: its icon, name and item count (a short-lived kernel listing). */
function FolderSummary({ ctx, uri, entry, compact }: { ctx: PluginContext; uri: string; entry: VfsEntry; compact: boolean }) {
  const [count, setCount] = useState<number | null | "error">(null);
  useEffect(() => {
    let live = true;
    const listing = ctx.listings.create();
    let closed = false;
    const done = () => {
      if (closed) return;
      closed = true;
      clearTimeout(timer);
      unsubscribe();
      listing.close();
    };
    const check = () => {
      const s = listing.getState();
      if (s.status === "complete") {
        if (live) setCount(s.total);
        done();
      } else if (s.status === "error") {
        if (live) setCount("error");
        done();
      }
    };
    const unsubscribe = listing.subscribe(check);
    const timer = setTimeout(done, COUNT_TIMEOUT_MS);
    listing.open(uri).then(check, () => live && setCount("error"));
    return () => {
      live = false;
      done();
    };
  }, [ctx, uri]);
  const icon = ctx.icons.forEntry(entry.name || "folder", "directory");
  const label = count === null ? "Counting…" : count === "error" ? "Can’t read this folder" : `${count.toLocaleString()} ${count === 1 ? "item" : "items"}`;
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-1.5 p-4 text-center">
      <Icon name={icon.icon} size={compact ? 56 : 88} strokeWidth={1.25} color={icon.color ? `var(${icon.color})` : "var(--color-folder)"} />
      <div className="mt-1 max-w-full text-sm font-semibold [overflow-wrap:anywhere]">{entry.name || uri}</div>
      <div className="text-xs text-muted-foreground">
        {label}
        {entry.modified ? ` · ${new Date(entry.modified).toLocaleString()}` : ""}
      </div>
    </div>
  );
}
