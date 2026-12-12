// Quick Look: the `quicklook` surface in a host overlay over the main area.
// Space or Esc closes it; ←/→ step through the selection, or through the
// listing when one item is selected (moving the selection with it, as Finder
// does).

import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { basename, usePluginContext, type OverlayProps } from "@atomo/sdk";
import { IconButton } from "@atomo/ui";
import { PreviewHost } from "./PreviewHost";
import { step } from "./select";

export interface QuickLookProps {
  uris: string[];
  onClosed(): void;
}

const FORWARD = new Set(["ArrowRight", "ArrowDown"]);
const BACK = new Set(["ArrowLeft", "ArrowUp"]);

export function QuickLook({ uris, onClosed, close }: QuickLookProps & OverlayProps) {
  const ctx = usePluginContext();
  const [list, setList] = useState(uris);
  const [index, setIndex] = useState(0);
  const root = useRef<HTMLDivElement>(null);
  const uri = list[index] ?? list[0]!;

  useEffect(() => {
    // After the dialog's own initial focus, so ←/→ and Space reach us.
    const raf = requestAnimationFrame(() => root.current?.focus());
    return () => {
      cancelAnimationFrame(raf);
      onClosed();
    };
  }, [onClosed]);

  const move = async (delta: number) => {
    if (list.length > 1) {
      const next = step(index, list.length, delta);
      if (next !== null) setIndex(next);
      return;
    }
    const pane = ctx.workbench.activePane();
    if (!pane) return;
    const total = pane.listing.getState().total;
    const focus = pane.tab().selection.focusIndex;
    const next = Math.max(0, Math.min(total - 1, focus + delta));
    if (total === 0 || next === focus) return;
    pane.select({ type: "move", index: next });
    pane.viewHandle()?.focusIndex(next);
    const [u] = await ctx.workbench.resolveSelection();
    if (u) setList([u]);
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const target = e.target as HTMLElement;
    // Media controls and fields keep their own keys; buttons keep Space.
    if (target.closest("video, audio, input, textarea, select, iframe, [role=menu], [role=menuitem], [role=slider]")) return;
    if (e.key === " " && !target.closest("button")) {
      e.preventDefault();
      close();
    } else if ((FORWARD.has(e.key) || BACK.has(e.key)) && !target.closest("[role=document]")) {
      // Inside a scrolling document the arrows scroll instead.
      e.preventDefault();
      void move(FORWARD.has(e.key) ? 1 : -1);
    }
  };

  const leading = (
    <div className="flex min-w-0 flex-1 items-baseline gap-2">
      <span className="truncate text-sm font-semibold" title={uri}>
        {basename(uri) || uri}
      </span>
      {list.length > 1 && (
        <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
          {index + 1} of {list.length}
        </span>
      )}
    </div>
  );
  const trailing = (
    <>
      {list.length > 1 && (
        <>
          <IconButton icon="chevron-left" label="Previous" onPress={() => void move(-1)} />
          <IconButton icon="chevron-right" label="Next" onPress={() => void move(1)} />
        </>
      )}
      <IconButton icon="close" label="Close" onPress={close} />
    </>
  );

  return (
    <div className="flex min-w-0 flex-col outline-none" ref={root} tabIndex={-1} onKeyDown={onKeyDown} aria-label="Quick Look">
      <PreviewHost key={uri} uri={uri} surface="quicklook" leading={leading} trailing={trailing} />
    </div>
  );
}
