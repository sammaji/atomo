// The palette overlay. The host frames it (a top-anchored modal); this renders
// the input, the merged results of the routed providers and a hint footer.
// Ranking is ours (fuzzy, with recency boosts); cmdk handles keyboard and focus.

import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { type OverlayProps, type PaletteProviderContribution } from "@atomo/sdk";
import { Badge, Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList, CommandShortcut, Icon, Kbd, Spinner, cn } from "@atomo/ui";
import { highlight, rank, route, type PaletteItem, type PaletteProvider, type Ranked } from "./model";

export interface PaletteProps {
  initial: string;
  providers(): readonly PaletteProviderContribution[];
  impl(id: string): PaletteProvider | undefined;
  onError(provider: string, e: unknown): void;
}

const itemKey = (x: Ranked, i: number) => `${i}:${x.item.id}`;

export function Palette({ initial, providers, impl, onError, close }: PaletteProps & OverlayProps) {
  const [input, setInput] = useState(initial);
  const [results, setResults] = useState<Record<string, PaletteItem[]>>({});
  const [pending, setPending] = useState(0);
  const [selected, setSelected] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);
  const all = useMemo(() => providers(), [providers]);
  const r = useMemo(() => route(input, all), [input, all]);
  const routeKey = r.providers.map((p) => p.id).join(",");

  // The caret goes after the prefix the palette was opened with.
  useLayoutEffect(() => {
    const el = inputRef.current;
    if (el) el.setSelectionRange(el.value.length, el.value.length);
  }, []);

  // Every routed provider runs concurrently; a keystroke aborts the previous round.
  useEffect(() => {
    const controller = new AbortController();
    // The previous round's results stay until new ones arrive, so typing doesn't flicker.
    setPending(r.providers.length);
    for (const p of r.providers) {
      const provider = impl(p.id);
      if (!provider) {
        setPending((n) => n - 1);
        continue;
      }
      Promise.resolve()
        .then(() => provider.provide(r.query, controller.signal))
        .then(
          (items) => {
            if (!controller.signal.aborted) setResults((prev) => ({ ...prev, [p.id]: items }));
          },
          (e: unknown) => !controller.signal.aborted && onError(p.id, e),
        )
        .finally(() => !controller.signal.aborted && setPending((n) => n - 1));
    }
    return () => controller.abort();
    // The route and the query identify a round.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [routeKey, r.query, impl]);

  const ranked = useMemo(() => rank(r.providers.flatMap((p) => results[p.id] ?? []), r.query), [results, r]);

  useEffect(() => setSelected(ranked[0] ? itemKey(ranked[0], 0) : ""), [ranked]);

  const run = (x: Ranked) => {
    if (x.item.disabled) return;
    close();
    void Promise.resolve(x.item.run()).catch((e: unknown) => onError("run", e));
  };

  const mode = r.active ?? all.find((p) => p.prefix === ">") ?? null;
  const loading = pending > 0 && ranked.length === 0;

  return (
    <Command shouldFilter={false} loop value={selected} onValueChange={setSelected} className="max-h-[min(70vh,560px)] rounded-none bg-transparent" data-focus-part="palette" label="Palette">
      <CommandInput
        ref={inputRef}
        autoFocus
        value={input}
        onValueChange={setInput}
        placeholder={mode?.placeholder ?? "Type a command, > for commands, / for folders, @ for tabs"}
        aria-label="Palette"
      />
      <CommandList className="max-h-none min-h-0 flex-1 px-1.5 py-1">
        {!loading && <CommandEmpty className="py-10 text-center text-sm text-muted-foreground">{emptyText(r.active, r.query)}</CommandEmpty>}
        {loading && (
          <div className="flex items-center justify-center gap-2 py-10 text-sm text-muted-foreground">
            <Spinner size="s" /> Searching…
          </div>
        )}
        {ranked.length > 0 && (
          <CommandGroup heading={mode?.title}>
            {ranked.map((x, i) => (
              <Row key={itemKey(x, i)} value={itemKey(x, i)} x={x} onRun={() => run(x)} />
            ))}
          </CommandGroup>
        )}
      </CommandList>
      <div className="flex items-center gap-3 overflow-hidden border-t bg-muted/40 px-3 py-2 text-2xs whitespace-nowrap text-muted-foreground" aria-hidden>
        {r.active && <Badge tone="accent">{r.active.title}</Badge>}
        {pending > 0 && !loading && <Spinner size="s" label="Searching" />}
        <span className="flex items-center gap-1">
          <Kbd>↑↓</Kbd> navigate
        </span>
        <span className="flex items-center gap-1">
          <Kbd>↩</Kbd> run
        </span>
        <span className="flex items-center gap-1">
          <Kbd>esc</Kbd> close
        </span>
        <span className="ml-auto flex gap-3">
          {all
            .filter((p) => p.prefix && p !== r.active)
            .map((p) => (
              <span key={p.id} className="flex items-center gap-1">
                <Kbd>{p.prefix}</Kbd> {p.title.toLowerCase()}
              </span>
            ))}
        </span>
      </div>
    </Command>
  );
}

function emptyText(active: PaletteProviderContribution | null, query: string): string {
  if (!active || active.prefix === ">") return query ? `No commands match “${query}”` : "No commands";
  if (active.prefix === "/") return query ? "Type a folder path" : "Type a path, or pick a recent location";
  if (active.prefix === "@") return query ? `No tabs or recent locations match “${query}”` : "No open tabs or recent locations";
  return query ? `No results for “${query}”` : `${active.title}: no results`;
}

function Row({ x, value, onRun }: { x: Ranked; value: string; onRun(): void }) {
  const { item, match } = x;
  const label = match && match.positions.length ? highlight(item.label, match.positions) : [{ text: item.label, hit: false }];
  return (
    <CommandItem value={value} disabled={item.disabled} onSelect={onRun} className="h-8 gap-2.5 rounded-md px-2">
      <Icon name={item.icon ?? "command"} size={16} color={item.iconColor} className={cn(!item.iconColor && "text-muted-foreground")} />
      <span className="flex min-w-0 flex-1 items-baseline gap-2 overflow-hidden whitespace-nowrap">
        <span className="truncate">
          {label.map((part, i) =>
            part.hit ? (
              <mark key={i} className="bg-transparent font-semibold text-inherit underline decoration-primary underline-offset-2">
                {part.text}
              </mark>
            ) : (
              <span key={i}>{part.text}</span>
            ),
          )}
        </span>
        {item.description && <span className="min-w-0 truncate text-xs text-muted-foreground">{item.description}</span>}
      </span>
      {item.attribution && <span className="shrink-0 text-2xs text-muted-foreground">{item.attribution}</span>}
      {item.shortcut && <CommandShortcut>{item.shortcut}</CommandShortcut>}
    </CommandItem>
  );
}
