// Layout primitives: Stack, Inline, Grid, ScrollView and Split.

import { createElement, useEffect, useRef, type CSSProperties, type JSX, type ReactNode } from "react";
import type { PanelImperativeHandle } from "react-resizable-panels";
import { cn } from "../lib/utils";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "../shadcn/resizable";

export type Space = "none" | "xs" | "s" | "m" | "l" | "xl";

const GAP: Record<Space, string> = { none: "gap-0", xs: "gap-1", s: "gap-2", m: "gap-3", l: "gap-4", xl: "gap-6" };
const PAD: Record<Space, string> = { none: "p-0", xs: "p-1", s: "p-2", m: "p-3", l: "p-4", xl: "p-6" };
const ALIGN = { start: "items-start", center: "items-center", end: "items-end", stretch: "items-stretch", baseline: "items-baseline" } as const;
const JUSTIFY = { start: "justify-start", center: "justify-center", end: "justify-end", between: "justify-between" } as const;

interface BoxProps {
  className?: string;
  style?: CSSProperties;
  children?: ReactNode;
  as?: keyof JSX.IntrinsicElements;
}

export interface StackProps extends BoxProps {
  gap?: Space;
  align?: "start" | "center" | "end" | "stretch";
  padding?: Space;
  grow?: boolean;
}

export function Stack({ gap, align, padding, grow, as = "div", className, style, children }: StackProps) {
  return createElement(
    as,
    { className: cn("flex min-w-0 flex-col", gap && GAP[gap], padding && PAD[padding], align && ALIGN[align], grow && "min-h-0 flex-1", className), style },
    children,
  );
}

export interface InlineProps extends BoxProps {
  gap?: Space;
  align?: "start" | "center" | "end" | "baseline" | "stretch";
  justify?: "start" | "center" | "end" | "between";
  wrap?: boolean;
  padding?: Space;
  grow?: boolean;
}

export function Inline({ gap, align = "center", justify, wrap, padding, grow, as = "div", className, style, children }: InlineProps) {
  return createElement(
    as,
    {
      className: cn(
        "flex min-w-0 flex-row",
        gap && GAP[gap],
        padding && PAD[padding],
        ALIGN[align],
        justify && JUSTIFY[justify],
        wrap && "flex-wrap",
        grow && "min-w-0 flex-1",
        className,
      ),
      style,
    },
    children,
  );
}

export interface GridProps extends BoxProps {
  columns: number | string;
  gap?: Space;
}

export function Grid({ columns, gap, as = "div", className, style, children }: GridProps) {
  const gridTemplateColumns = typeof columns === "number" ? `repeat(${columns}, minmax(0, 1fr))` : columns;
  return createElement(as, { className: cn("grid", gap && GAP[gap], className), style: { gridTemplateColumns, ...style } }, children);
}

export interface ScrollViewProps {
  axis?: "y" | "x" | "both";
  className?: string;
  style?: CSSProperties;
  children?: ReactNode;
}

const AXIS = { y: "overflow-y-auto overflow-x-hidden", x: "overflow-x-auto overflow-y-hidden", both: "overflow-auto" } as const;

export function ScrollView({ axis = "y", className, style, children }: ScrollViewProps) {
  return (
    <div className={cn("min-h-0 min-w-0 overscroll-contain", AXIS[axis], className)} style={style}>
      {children}
    </div>
  );
}

export interface SplitProps {
  orientation?: "horizontal" | "vertical";
  /** Which child keeps a fixed pixel size; the other one takes the rest. */
  primary?: "start" | "end";
  /** Pixel size of the primary child; changes from outside are applied. */
  size?: number;
  defaultSize?: number;
  minSize?: number;
  maxSize?: number;
  onSizeChange?(px: number): void;
  /** Collapse the primary child (it stays mounted, so its state survives). */
  primaryHidden?: boolean;
  separatorLabel?: string;
  children: [ReactNode, ReactNode];
  className?: string;
  style?: CSSProperties;
}

/** Two resizable regions: a fixed-size primary one and a flexible one. */
export function Split({
  orientation = "horizontal",
  primary = "start",
  size,
  defaultSize = 240,
  minSize = 120,
  maxSize = 600,
  onSizeChange,
  primaryHidden = false,
  separatorLabel = "Resize",
  children,
  className,
  style,
}: SplitProps) {
  const panel = useRef<PanelImperativeHandle | null>(null);
  const reported = useRef<number | null>(null);
  const hidden = useRef(primaryHidden);
  hidden.current = primaryHidden;

  useEffect(() => {
    const p = panel.current;
    if (!p) return;
    if (primaryHidden) p.collapse();
    else {
      p.expand();
      if (size !== undefined) p.resize(size);
    }
    // `size` is applied by its own effect; this one only follows visibility.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [primaryHidden]);

  useEffect(() => {
    const p = panel.current;
    if (!p || size === undefined || hidden.current || size === reported.current) return;
    p.resize(size);
  }, [size]);

  const [first, second] = children;
  const primaryPanel = (
    <ResizablePanel
      key="primary"
      panelRef={panel}
      defaultSize={primaryHidden ? 0 : (size ?? defaultSize)}
      minSize={minSize}
      maxSize={maxSize}
      collapsible
      collapsedSize={0}
      groupResizeBehavior="preserve-pixel-size"
      className="flex min-h-0 min-w-0 flex-col overflow-hidden"
      inert={primaryHidden || undefined}
      onResize={(s) => {
        const px = Math.round(s.inPixels);
        if (hidden.current || px === 0 || px === reported.current) return;
        reported.current = px;
        onSizeChange?.(px);
      }}
    >
      {primary === "start" ? first : second}
    </ResizablePanel>
  );
  const flexPanel = (
    <ResizablePanel key="flex" className="flex min-h-0 min-w-0 flex-col overflow-hidden">
      {primary === "start" ? second : first}
    </ResizablePanel>
  );
  const handle = (
    <ResizableHandle
      key="handle"
      aria-label={separatorLabel}
      disabled={primaryHidden}
      className={cn("data-[separator]:hover:bg-primary/60 data-[separator]:focus-visible:bg-primary", primaryHidden && "pointer-events-none opacity-0")}
    />
  );
  return (
    <ResizablePanelGroup orientation={orientation} className={cn("min-h-0 min-w-0", className)} style={style}>
      {primary === "start" ? [primaryPanel, handle, flexPanel] : [flexPanel, handle, primaryPanel]}
    </ResizablePanelGroup>
  );
}
