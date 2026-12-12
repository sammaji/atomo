// A read-only diff: unified or side by side, with optional actions per hunk
// and per selected line (a git UI's stage / unstage / discard). Content is
// rendered as text only.

import { useMemo, useState, type MouseEvent, type ReactNode } from "react";
import { cn } from "../../lib/utils";
import { Button } from "../inputs";
import { Badge, type BadgeProps } from "../text";
import type { IconRef } from "../icons";
import { diffStats, hunkPatch, linesPatch, parseUnifiedDiff, splitRows, type DiffFile, type DiffFileStatus, type DiffHunk, type DiffLine } from "./parse";

export interface DiffAction {
  id: string;
  label: string;
  icon?: IconRef;
}

export interface DiffHunkEvent {
  action: string;
  /** The file's display path. */
  file: string;
  hunk: number;
  /** The hunk as a patch for `git apply`. */
  patch: string;
}

export interface DiffLineEvent {
  action: string;
  file: string;
  hunk: number;
  /** Indices into the hunk's lines. */
  lines: number[];
  /** Only the selected lines as a patch for `git apply`. */
  patch: string;
}

export interface DiffViewProps {
  diff: string;
  mode?: "unified" | "split";
  /** Buttons on every hunk header, e.g. Stage / Discard. */
  hunkActions?: readonly DiffAction[];
  onHunkAction?(event: DiffHunkEvent): void;
  /** Shown for the selected change lines (click a line, shift-click extends within the hunk). */
  lineActions?: readonly DiffAction[];
  onLineAction?(event: DiffLineEvent): void;
  wrap?: boolean;
  /** Shown when the diff has no files. */
  emptyText?: string;
  /** Cap on rendered lines (default 20000); the rest is summarised. */
  maxLines?: number;
  "aria-label": string;
  className?: string;
}

interface Selection {
  file: number;
  hunk: number;
  anchor: number;
  lines: number[];
}

const STATUS_TONE: Record<DiffFileStatus, NonNullable<BadgeProps["tone"]>> = {
  modified: "info",
  added: "success",
  deleted: "danger",
  renamed: "accent",
  binary: "neutral",
};

const ROW_TONE: Record<DiffLine["kind"], string> = {
  context: "",
  add: "bg-success/10",
  del: "bg-destructive/10",
  meta: "text-muted-foreground italic",
};

const MARK: Record<DiffLine["kind"], string> = { context: " ", add: "+", del: "-", meta: "" };
const MARK_TONE: Record<DiffLine["kind"], string> = { context: "", add: "text-success", del: "text-destructive", meta: "" };

const GUTTER = "w-[1%] select-none px-2 text-right align-top text-muted-foreground/70 tabular-nums whitespace-nowrap";

function isChange(l: DiffLine | null | undefined): boolean {
  return l?.kind === "add" || l?.kind === "del";
}

function range(a: number, b: number): number[] {
  const out: number[] = [];
  for (let i = Math.min(a, b); i <= Math.max(a, b); i++) out.push(i);
  return out;
}

/** The `data-*` address of a clicked line. */
function lineAddress(target: EventTarget | null): { file: number; hunk: number; line: number } | null {
  const row = (target as HTMLElement | null)?.closest?.("[data-line]") as HTMLElement | null;
  if (!row) return null;
  const file = Number(row.dataset.file);
  const hunk = Number(row.dataset.hunk);
  const line = Number(row.dataset.line);
  return Number.isInteger(file) && Number.isInteger(hunk) && Number.isInteger(line) ? { file, hunk, line } : null;
}

export function DiffView({ diff, mode = "unified", hunkActions, onHunkAction, lineActions, onLineAction, wrap, emptyText = "No changes", maxLines = 20_000, className, ...rest }: DiffViewProps) {
  const files = useMemo(() => parseUnifiedDiff(diff), [diff]);
  const [selection, setSelection] = useState<{ diff: string; sel: Selection } | null>(null);
  // Selection belongs to one diff text; a new diff starts without one.
  const sel = selection?.diff === diff ? selection.sel : null;
  const selectable = !!lineActions?.length;

  const onClick = (e: MouseEvent<HTMLDivElement>) => {
    if (!selectable) return;
    const at = lineAddress(e.target);
    if (!at) return;
    const line = files[at.file]?.hunks[at.hunk]?.lines[at.line];
    if (!isChange(line)) return;
    if (e.shiftKey && sel && sel.file === at.file && sel.hunk === at.hunk) {
      setSelection({ diff, sel: { ...sel, lines: range(sel.anchor, at.line) } });
    } else if (sel && sel.file === at.file && sel.hunk === at.hunk && sel.lines.length === 1 && sel.lines[0] === at.line) {
      setSelection(null);
    } else {
      setSelection({ diff, sel: { file: at.file, hunk: at.hunk, anchor: at.line, lines: [at.line] } });
    }
  };

  if (files.length === 0) {
    return (
      <div role="status" aria-label={rest["aria-label"]} className={cn("p-4 text-center text-sm text-muted-foreground", className)}>
        {emptyText}
      </div>
    );
  }

  let budget = maxLines;
  let hidden = 0;
  const body: ReactNode[] = [];
  files.forEach((file, fi) => {
    body.push(<FileHeader key={`f${fi}`} file={file} />);
    file.hunks.forEach((hunk, hi) => {
      if (budget <= 0) {
        hidden += hunk.lines.length;
        return;
      }
      budget -= hunk.lines.length;
      const selected = sel && sel.file === fi && sel.hunk === hi ? sel.lines.filter((i) => isChange(hunk.lines[i])) : [];
      body.push(
        <HunkHeader
          key={`h${fi}.${hi}`}
          hunk={hunk}
          actions={hunkActions}
          onAction={onHunkAction && ((action) => onHunkAction({ action, file: file.path, hunk: hi, patch: hunkPatch(file, hi) }))}
          selectedCount={selected.length}
          lineActions={lineActions}
          onLineAction={
            onLineAction &&
            ((action) => {
              onLineAction({ action, file: file.path, hunk: hi, lines: selected, patch: linesPatch(file, hi, selected) });
              setSelection(null);
            })
          }
        />,
      );
      body.push(
        mode === "split" ? (
          <SplitHunk key={`b${fi}.${hi}`} file={fi} index={hi} hunk={hunk} selected={selected} wrap={wrap} />
        ) : (
          <UnifiedHunk key={`b${fi}.${hi}`} file={fi} index={hi} hunk={hunk} selected={selected} wrap={wrap} />
        ),
      );
    });
  });

  const stats = diffStats(files);
  return (
    <div
      role="region"
      aria-label={rest["aria-label"]}
      className={cn("min-w-0 font-mono text-xs leading-5 select-text", selectable && "[&_[data-change]]:cursor-pointer", className)}
      onClick={onClick}
    >
      <div className="sr-only">
        {stats.files} files changed, {stats.additions} additions, {stats.deletions} deletions
      </div>
      {body}
      {hidden > 0 && <div className="px-3 py-2 font-sans text-muted-foreground">{hidden} more lines not shown.</div>}
    </div>
  );
}

function FileHeader({ file }: { file: DiffFile }) {
  const s = diffStats([file]);
  const renamed = file.status === "renamed" && file.oldPath && file.oldPath !== file.newPath;
  return (
    <div className="sticky top-0 z-[1] flex min-w-0 items-center gap-2 border-y bg-muted px-3 py-1 font-sans text-sm">
      <span className="min-w-0 flex-1 truncate font-medium" title={file.path}>
        {renamed ? `${file.oldPath} → ${file.newPath}` : file.path}
      </span>
      <Badge tone={STATUS_TONE[file.status]}>{file.status}</Badge>
      {s.additions > 0 && <span className="text-xs text-success tabular-nums">+{s.additions}</span>}
      {s.deletions > 0 && <span className="text-xs text-destructive tabular-nums">−{s.deletions}</span>}
    </div>
  );
}

interface HunkHeaderProps {
  hunk: DiffHunk;
  actions?: readonly DiffAction[];
  onAction?(action: string): void;
  selectedCount: number;
  lineActions?: readonly DiffAction[];
  onLineAction?(action: string): void;
}

function HunkHeader({ hunk, actions, onAction, selectedCount, lineActions, onLineAction }: HunkHeaderProps) {
  const range = `@@ -${hunk.oldStart},${hunk.oldLines} +${hunk.newStart},${hunk.newLines} @@`;
  return (
    <div className="flex min-w-0 items-center gap-2 bg-info/8 px-3 py-0.5 text-muted-foreground">
      <span className="min-w-0 flex-1 truncate" title={hunk.header}>
        {range}
        {hunk.section && <span className="ml-2 text-foreground/80">{hunk.section}</span>}
      </span>
      {selectedCount > 0 && onLineAction && lineActions?.length ? (
        <span className="flex shrink-0 items-center gap-1 font-sans">
          <span className="text-xs">{selectedCount} selected</span>
          {lineActions.map((a) => (
            <Button key={a.id} size="s" variant="secondary" icon={a.icon} onPress={() => onLineAction(a.id)}>
              {a.label}
            </Button>
          ))}
        </span>
      ) : null}
      {onAction && actions?.length ? (
        <span className="flex shrink-0 items-center gap-1 font-sans">
          {actions.map((a) => (
            <Button key={a.id} size="s" variant="ghost" icon={a.icon} onPress={() => onAction(a.id)}>
              {a.label}
            </Button>
          ))}
        </span>
      ) : null}
    </div>
  );
}

interface HunkBodyProps {
  file: number;
  index: number;
  hunk: DiffHunk;
  selected: readonly number[];
  wrap?: boolean;
}

const textCell = (wrap?: boolean) => cn("px-2 align-top", wrap ? "whitespace-pre-wrap [overflow-wrap:anywhere]" : "whitespace-pre");

function UnifiedHunk({ file, index, hunk, selected, wrap }: HunkBodyProps) {
  const chosen = new Set(selected);
  return (
    <div className={cn(!wrap && "overflow-x-auto")}>
      <table className="w-full border-collapse">
        <tbody>
          {hunk.lines.map((l, i) => (
            <tr
              key={i}
              data-file={file}
              data-hunk={index}
              data-line={i}
              data-change={isChange(l) || undefined}
              aria-selected={chosen.has(i) || undefined}
              className={cn(ROW_TONE[l.kind], chosen.has(i) && "outline outline-1 -outline-offset-1 outline-ring bg-selection/15")}
            >
              <td className={GUTTER}>{l.oldNo ?? ""}</td>
              <td className={GUTTER}>{l.newNo ?? ""}</td>
              <td className={cn("w-[1%] select-none pl-1", MARK_TONE[l.kind])}>{MARK[l.kind]}</td>
              <td className={textCell(wrap)}>{l.text}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function SplitHunk({ file, index, hunk, selected, wrap }: HunkBodyProps) {
  const chosen = new Set(selected);
  const indexOf = new Map(hunk.lines.map((l, i) => [l, i]));
  const rows = splitRows(hunk);
  const side = (l: DiffLine | null, which: "left" | "right") => {
    if (!l) return [<td key={`${which}n`} className={cn(GUTTER, "bg-muted/40")} />, <td key={`${which}t`} className="bg-muted/40" />];
    const i = indexOf.get(l)!;
    const meta = l.kind === "meta";
    const no = which === "left" ? l.oldNo : l.newNo;
    const tone = meta ? ROW_TONE.meta : l.kind === "context" ? "" : ROW_TONE[l.kind];
    const isSel = chosen.has(i) && isChange(l);
    return [
      <td key={`${which}n`} className={cn(GUTTER, tone)}>
        {no ?? ""}
      </td>,
      <td
        key={`${which}t`}
        data-file={file}
        data-hunk={index}
        data-line={i}
        data-change={isChange(l) || undefined}
        aria-selected={isSel || undefined}
        className={cn(textCell(wrap), "w-1/2", tone, isSel && "outline outline-1 -outline-offset-1 outline-ring bg-selection/15")}
      >
        {!meta && <span className={cn("mr-1 select-none", MARK_TONE[l.kind])}>{MARK[l.kind]}</span>}
        {l.text}
      </td>,
    ];
  };
  return (
    <div className={cn(!wrap && "overflow-x-auto")}>
      <table className="w-full table-fixed border-collapse [&_td:nth-child(1)]:w-12 [&_td:nth-child(3)]:w-12">
        <tbody>
          {rows.map((r, i) => (
            <tr key={i}>
              {side(r.left, "left")}
              {side(r.right, "right")}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
