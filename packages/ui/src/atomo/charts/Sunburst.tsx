// A ring chart ("sunburst") over a value tree, drawn as SVG: the focus is
// the center disk, each ring one level further down. Click an arc to select
// it and zoom into it; the center disk (or Backspace/Escape) zooms out.

import { useMemo } from "react";
import { cn } from "../../lib/utils";
import { fitLabel, useChartState } from "./chartState";
import { arcPath, branchIndex, formatValue, nodeColor, sunburstLayout, type HierarchyChartProps, type SunburstArc } from "./hierarchy";

/** Arcs narrower than this (px along their middle) are not drawn. */
const MIN_ARC_PX = 1.5;

export function Sunburst(props: HierarchyChartProps) {
  const { root, selectedId, maxDepth = 4, valueFormat = "number", className } = props;
  const chart = useChartState(props);
  const { size, focus } = chart;
  const cx = size.width / 2;
  const cy = size.height / 2;
  const radius = Math.max(0, Math.min(size.width, size.height) / 2 - 4);
  const ring = radius / (maxDepth + 1);

  const arcs = useMemo(() => sunburstLayout(focus, { maxDepth, minAngle: ring > 0 ? MIN_ARC_PX / (ring * 1.5) : 0.01 }), [focus, maxDepth, ring]);
  const branches = useMemo(() => branchIndex(focus), [focus]);

  const shapes = useMemo(
    () =>
      arcs.map((a) => {
        if (a.depth === 0) return null;
        const { fill, opacity } = nodeColor(a.node, branches.get(a.node.id) ?? 0, a.depth - 1);
        const selected = a.node.id === selectedId;
        return (
          <path
            key={a.node.id}
            data-id={a.node.id}
            d={arcPath(cx, cy, a.a0, a.a1, a.r0 * ring, a.r1 * ring)}
            fill={fill}
            fillOpacity={opacity}
            stroke={selected ? "var(--color-foreground)" : "var(--color-background)"}
            strokeWidth={selected ? 2 : 0.75}
          />
        );
      }),
    [arcs, branches, selectedId, cx, cy, ring],
  );
  const labels = useMemo(() => arcs.map((a) => arcLabel(a, cx, cy, ring)), [arcs, cx, cy, ring]);

  const zoomed = focus.id !== root.id;
  const centerText = fitLabel(focus.label, ring * 1.8);
  return (
    <div ref={chart.containerRef} className={cn("relative min-h-0 min-w-0 flex-1 overflow-hidden select-none", className)}>
      <svg
        role="img"
        aria-label={props["aria-label"]}
        width={size.width}
        height={size.height}
        className="block outline-none focus-visible:ring-2 focus-visible:ring-ring/50"
        {...chart.svgProps}
      >
        <circle
          data-id={focus.id}
          cx={cx}
          cy={cy}
          r={ring}
          fill="var(--color-muted)"
          stroke={focus.id === selectedId ? "var(--color-foreground)" : "none"}
          className={zoomed ? "cursor-pointer" : undefined}
        />
        {shapes}
        <g className="pointer-events-none">{labels}</g>
        <g className="pointer-events-none" textAnchor="middle">
          {centerText && (
            <text x={cx} y={cy - 2} className="fill-foreground text-[12px]" fontWeight={600}>
              {centerText}
            </text>
          )}
          <text x={cx} y={cy + 13} className="fill-muted-foreground text-[11px]">
            {formatValue(focus.value, valueFormat)}
          </text>
          {zoomed && (
            <text x={cx} y={cy + 27} className="fill-muted-foreground text-[10px]">
              ↑
            </text>
          )}
        </g>
      </svg>
      {chart.overlay}
    </div>
  );
}

/** A radial label across the ring, when the arc is wide enough for a line of text. */
function arcLabel(a: SunburstArc, cx: number, cy: number, ring: number) {
  if (a.depth === 0) return null;
  const mid = (a.a0 + a.a1) / 2;
  const rMid = ((a.r0 + a.r1) / 2) * ring;
  if ((a.a1 - a.a0) * rMid < 12) return null;
  const text = fitLabel(a.node.label, ring - 6, 6);
  if (!text) return null;
  const deg = (mid * 180) / Math.PI;
  // Keep text upright: flip it on the left half of the circle.
  const flip = mid > Math.PI;
  const rotate = flip ? deg + 90 : deg - 90;
  const x = cx + rMid * Math.sin(mid);
  const y = cy - rMid * Math.cos(mid);
  return (
    <text key={a.node.id} x={x} y={y} transform={`rotate(${rotate.toFixed(1)} ${x.toFixed(1)} ${y.toFixed(1)})`} textAnchor="middle" dominantBaseline="central" className="fill-foreground text-[10px]">
      {text}
    </text>
  );
}
