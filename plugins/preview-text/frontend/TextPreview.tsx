// The text/code and hex previewers. Content is fetched from the capability URL
// in Range-sized pages ("Load more"), decoded incrementally and rendered as
// plain text nodes in a virtualized, line-numbered, monospace view: no markup
// is ever interpreted. Binary content (a NUL early on) switches to a
// hex dump; the toggle switches back. Fetches are aborted when the resource
// changes or the view unmounts.

import { useCallback, useEffect, useLayoutEffect, useReducer, useRef, useState } from "react";
import { formatSize, layout, previewerProps, type PreviewerProps, type ViewProps } from "@atomo/sdk";
import { Button, EmptyState, Spinner, Text, cn } from "@atomo/ui";
import { CHUNK, RangeSource } from "./source";
import { displayLine, HEX_WIDTH, hexRow, looksBinary, TextLines } from "./text";

const LINE_HEIGHT = 18;
const OVERSCAN = 20;
/** First page: smaller in the inspector pane. */
const FIRST_PAGE = { pane: 64 * 1024, quicklook: CHUNK, tab: CHUNK } as const;
/** "Load more" stops here; the rest is for an external editor. */
const MAX_LOADED = 16 * 1024 * 1024;


export function TextPreview({ props }: ViewProps) {
  const p = previewerProps(props);
  return p ? <TextView key={p.url} {...p} hex={false} /> : null;
}

export function HexPreview({ props }: ViewProps) {
  const p = previewerProps(props);
  return p ? <TextView key={p.url} {...p} hex /> : null;
}

interface Model {
  source: RangeSource;
  lines: TextLines;
  binary: boolean | null;
  bytes: Uint8Array;
}

function TextView({ url, entry, surface, hex: forceHex }: PreviewerProps & { hex: boolean }) {
  const model = useRef<Model | null>(null);
  if (!model.current) {
    const first = FIRST_PAGE[surface] ?? CHUNK;
    model.current = { source: new RangeSource(url, entry.size, undefined, first), lines: new TextLines(), binary: null, bytes: new Uint8Array(0) };
  }
  const [, bump] = useReducer((n: number) => n + 1, 0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [hexMode, setHexMode] = useState<boolean | null>(forceHex ? true : null);
  const abort = useRef<AbortController | null>(null);

  const load = useCallback(async () => {
    const m = model.current!;
    abort.current?.abort();
    const ctl = new AbortController();
    abort.current = ctl;
    setLoading(true);
    try {
      const chunk = await m.source.next(ctl.signal);
      if (ctl.signal.aborted) return;
      if (m.binary === null) m.binary = looksBinary(chunk);
      m.lines.push(chunk, m.source.done);
      m.bytes = m.source.data();
      setError(null);
    } catch (e) {
      if (!ctl.signal.aborted) setError(e instanceof Error ? e.message : String(e));
    } finally {
      if (!ctl.signal.aborted) {
        setLoading(false);
        bump();
      }
    }
  }, []);

  useEffect(() => {
    void load();
    return () => abort.current?.abort();
  }, [load]);

  const m = model.current;
  const hex = hexMode ?? (forceHex || m.binary === true);
  const canLoadMore = !m.source.done && m.source.loaded < MAX_LOADED;

  if (error && m.source.loaded === 0) {
    // E.g. the webview refuses to `fetch` the capability URL (CORS/CSP): let the engine show it as text instead.
    return forceHex ? (
      <EmptyState icon="warning" title="Can’t read this file" description={error} />
    ) : (
      <iframe className="size-full border-0 bg-background" src={url} sandbox="" title={entry.name} referrerPolicy="no-referrer" />
    );
  }
  if (m.source.loaded === 0 && loading) {
    return (
      <div className="flex h-full items-center justify-center">
        <Spinner size="m" label="Loading" />
      </div>
    );
  }

  const rows = hex ? Math.ceil(m.bytes.length / HEX_WIDTH) : m.lines.count;
  const status = `${formatSize(m.source.loaded)}${m.source.total !== null && !m.source.done ? ` of ${formatSize(m.source.total)}` : ""}`;
  return (
    <div className="flex h-full min-h-0 flex-col bg-background">
      <Lines rows={rows} render={(i) => (hex ? <HexLine bytes={m.bytes} index={i} /> : <TextLine text={m.lines.lines[i] ?? ""} />)} gutter={hex ? 0 : String(rows).length} version={rows} />
      <div className={cn("flex shrink-0 items-center gap-2 border-t px-2", surface === "pane" ? "h-6" : "h-8")}>
        <Text size="xs" tone="muted">
          {hex ? "Hex" : `${rows.toLocaleString()} ${rows === 1 ? "line" : "lines"}`} · {status}
        </Text>
        <span className="flex-1" />
        {error && (
          <Text size="xs" tone="danger">
            {error}
          </Text>
        )}
        {canLoadMore && (
          <Button size="s" variant="ghost" isDisabled={loading} onPress={() => void load()}>
            {loading ? "Loading…" : "Load More"}
          </Button>
        )}
        {!forceHex && surface !== "pane" && (
          <Button size="s" variant="ghost" onPress={() => setHexMode(!hex)}>
            {hex ? "Text" : "Hex"}
          </Button>
        )}
      </div>
    </div>
  );
}

function TextLine({ text }: { text: string }) {
  return <span className="pl-1 text-foreground">{displayLine(text)}</span>;
}

function HexLine({ bytes, index }: { bytes: Uint8Array; index: number }) {
  const r = hexRow(bytes, index * HEX_WIDTH);
  return (
    <span className="pl-1 text-foreground">
      <span className="text-muted-foreground/70">{r.offset}</span>
      {"  "}
      {r.hex.padEnd(HEX_WIDTH * 3, " ")}
      {"  "}
      <span className="text-muted-foreground">{r.ascii}</span>
    </span>
  );
}

/** Fixed-height virtualized lines with an optional line-number gutter (`gutter` = digits). */
function Lines({ rows, render, gutter, version }: { rows: number; render(i: number): React.ReactNode; gutter: number; version: number }) {
  const scroller = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [height, setHeight] = useState(400);
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setHeight(el.clientHeight));
    ro.observe(el);
    setHeight(el.clientHeight);
    return () => ro.disconnect();
  }, []);
  const l = layout(rows, LINE_HEIGHT, height, scrollTop, OVERSCAN);
  const out = [];
  for (let i = l.start; i < l.end; i++) {
    out.push(
      <div key={i} className="absolute left-0 flex h-[18px] pr-3 leading-[18px] whitespace-pre" style={{ top: i * LINE_HEIGHT - l.realTop }}>
        {gutter > 0 && (
          <span className="sticky left-0 mr-2 shrink-0 border-r bg-background pr-2 text-right text-muted-foreground/60 select-none" style={{ width: `${gutter + 2}ch` }} aria-hidden>
            {i + 1}
          </span>
        )}
        {render(i)}
      </div>,
    );
  }
  return (
    <div ref={scroller} className="relative min-h-0 flex-1 overflow-auto font-mono text-xs outline-none select-text focus-visible:ring-2 focus-visible:ring-ring/40 focus-visible:ring-inset" tabIndex={0} onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)} data-version={version} role="document">
      <div className="relative w-max min-w-full" style={{ height: l.spacerHeight }}>
        <div className="absolute inset-x-0 top-0 will-change-transform" style={{ transform: `translateY(${scrollTop}px)` }}>
          {out}
        </div>
      </div>
    </div>
  );
}
