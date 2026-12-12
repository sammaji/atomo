// InlineEdit: a bare text field drawn over a label (inline rename in list and
// grid views). Enter or losing focus commits, Escape cancels; key and pointer
// events stay inside so the view underneath doesn't react to them.

import { useEffect, useRef, type CSSProperties } from "react";
import { cn } from "../lib/utils";

const GRACE_MS = 400;

export type InlineEditAction = "commit" | "cancel" | null;

/** What a key does in an inline editor (IME composition never commits). */
export function inlineEditKeyAction(key: string, isComposing = false): InlineEditAction {
  if (isComposing) return null;
  if (key === "Enter" || key === "Tab") return "commit";
  if (key === "Escape") return "cancel";
  return null;
}

export interface InlineEditProps {
  value: string;
  onChange(value: string): void;
  onCommit(value: string): void;
  onCancel(): void;
  /** Selected on mount, e.g. the name without its extension. Default: all. */
  selection?: [number, number];
  "aria-label"?: string;
  className?: string;
  style?: CSSProperties;
}

export function InlineEdit({ value, onChange, onCommit, onCancel, selection, className, style, ...rest }: InlineEditProps) {
  const input = useRef<HTMLInputElement>(null);
  const done = useRef(false);
  const latest = useRef(value);
  latest.current = value;
  const mountedAt = useRef(0);

  useEffect(() => {
    const el = input.current;
    if (!el) return;
    mountedAt.current = performance.now();
    el.focus({ preventScroll: true });
    const [start, end] = selection ?? [0, el.value.length];
    el.setSelectionRange(start, end);
    // Only on mount.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const finish = (action: "commit" | "cancel") => {
    if (done.current) return;
    done.current = true;
    if (action === "commit") onCommit(latest.current);
    else onCancel();
  };
  const stop = (e: { stopPropagation(): void }) => e.stopPropagation();

  return (
    <input
      ref={input}
      className={cn("m-0 h-5 min-w-10 rounded-sm border border-primary bg-background px-1 text-inherit text-foreground ring-2 ring-ring/40 outline-none select-text", className)}
      style={style}
      value={value}
      spellCheck={false}
      autoComplete="off"
      aria-label={rest["aria-label"] ?? "Name"}
      onChange={(e) => onChange(e.currentTarget.value)}
      onKeyDown={(e) => {
        e.stopPropagation();
        const action = inlineEditKeyAction(e.key, e.nativeEvent.isComposing);
        if (!action) return;
        e.preventDefault();
        finish(action);
      }}
      onBlur={() => {
        // Switching apps blurs too; Finder keeps editing then.
        if (typeof document !== "undefined" && !document.hasFocus()) return;
        // A closing menu or dialog restoring focus right after we mounted: take it back.
        if (performance.now() - mountedAt.current < GRACE_MS) {
          requestAnimationFrame(() => !done.current && input.current?.focus({ preventScroll: true }));
          return;
        }
        finish("commit");
      }}
      onMouseDown={stop}
      onClick={stop}
      onDoubleClick={stop}
      onContextMenu={stop}
      onPointerDown={stop}
    />
  );
}
