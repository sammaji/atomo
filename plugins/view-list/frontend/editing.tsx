// Inline rename (`LocationViewHandle.editName`) and dimmed cut items
// (`ops.clipboard` / `ops.clipboardChanged`) for the list view.

import { useCallback, useEffect, useRef, useState } from "react";
import { usePluginContext, type ListingHandle, type OpsClipboard } from "@atomo/sdk";

export interface RenameState {
  rowId: number;
  value: string;
  selection?: [number, number];
  resolve(value: string | undefined): void;
}

export function useInlineRename(listing: ListingHandle, scrollToIndex: (index: number) => void, onDone: () => void) {
  const [editing, setEditing] = useState<RenameState | null>(null);
  const current = useRef(editing);
  current.current = editing;

  const begin = useCallback(
    (index: number, options?: { value?: string; selection?: [number, number] }) =>
      new Promise<string | undefined>((resolve) => {
        const cached = listing.getRow(index);
        if (!cached?.fresh) {
          resolve(undefined);
          return;
        }
        current.current?.resolve(undefined);
        scrollToIndex(index);
        const next = { rowId: cached.row.id, value: options?.value ?? cached.row.name, selection: options?.selection, resolve };
        current.current = next;
        setEditing(next);
      }),
    [listing, scrollToIndex],
  );

  const finish = useCallback(
    (value: string | undefined) => {
      const cur = current.current;
      if (!cur) return;
      current.current = null;
      setEditing(null);
      cur.resolve(value);
      onDone();
    },
    [onDone],
  );

  const setValue = useCallback((value: string) => setEditing((e) => (e ? { ...e, value } : e)), []);

  // Unmounted mid-edit (location changed, view switched): cancel.
  useEffect(() => () => current.current?.resolve(undefined), []);

  return { editing, begin, finish, setValue };
}

function isClipboard(v: unknown): v is OpsClipboard {
  return !!v && typeof v === "object" && typeof (v as OpsClipboard).mode === "string" && Array.isArray((v as OpsClipboard).uris);
}

const norm = (uri: string) => (uri.length > 1 && uri.endsWith("/") ? uri.slice(0, -1) : uri);

/** URIs on the clipboard in `cut` mode (shown dimmed), or null. */
export function useCutUris(): { has(uri: string | null): boolean } | null {
  const ctx = usePluginContext();
  const [cut, setCut] = useState<ReadonlySet<string> | null>(null);
  useEffect(() => {
    let live = true;
    const apply = (c: OpsClipboard | null | undefined) => {
      if (live) setCut(c && c.mode === "cut" && c.uris.length ? new Set(c.uris.map(norm)) : null);
    };
    let sub: { dispose(): void } | null = null;
    try {
      ctx.kernel.call<OpsClipboard | null>("ops.clipboard").then(apply, () => {});
      sub = ctx.events.subscribe(["ops.clipboardChanged"], (e) => apply(isClipboard(e.payload) ? e.payload : null));
    } catch {
      // Not privileged or no atomo.ops: nothing to dim.
    }
    return () => {
      live = false;
      sub?.dispose();
    };
  }, [ctx]);
  return cut ? { has: (uri) => uri !== null && cut.has(norm(uri)) } : null;
}
