// A squarified treemap over a value tree, drawn as SVG. Click a cell to
// select it and zoom into it; the band at the top (or Backspace/Escape) zooms
// out. Labels are text nodes only.

import { useMemo } from "react";
import { cn } from "../../lib/utils";
import { fitLabel, useChartState } from "./chartState";
import { branchIndex, formatValue, nodeColor, treemapLayout, type HierarchyChartProps } from "./hierarchy";

const UP_BAND = 22;
const HEADER = 18;

export function Treemap(props: HierarchyChartProps) {
  const { root, selectedId, maxDepth = 3, valueFormat = "number", className } = props;
  const chart = useChartState(props);
  const { size, focus } = chart;
  const zoomed = focus.id !== root.id;
  const top = zoomed ? UP_BAND : 0;

  const cells = useMemo(
    () => treemapLayout(focus, { x: 0, y: top, w: size.width, h: Math.max(0, size.height - top) }, { maxDepth, headerHeight: HEADER, padding: 2, minArea: 9 }),
    [focus, size.width, size.height, top, maxDepth],
  );
  const branches = useMemo(() => branchIndex(focus), [focus]);

  const shapes = useMemo(
    () =>
      cells.map((c) => {
        if (c.depth === 0) return null;
        const { fill, opacity } = nodeColor(c.node, branches.get(c.node.id) ?? 0, c.depth - 1);
        const isParent = c.header > 0 || (c.node.children?.length ?? 0) > 0;
        const label = c.header > 0 ? fitLabel(c.node.label, c.w - 8) : c.h >= 16 ? fitLabel(c.node.label, c.w - 8) : "";
        const showValue = c.header === 0 && c.h >= 32 && label !== "";
        const selected = c.node.id === selectedId;
        return (
          <g key={c.node.id} data-id={c.node.id}>
            <rect
              x={c.x + 0.5}
              y={c.y + 0.5}
              width={Math.max(0, c.w - 1)}
              height={Math.max(0, c.h - 1)}
              rx={2}
              fill={fill}
              fillOpacity={isParent && c.header > 0 ? opacity * 0.45 : opacity}
              stroke={selected ? "var(--color-foreground)" : "var(--color-background)"}
              strokeWidth={selected ? 2 : 1}
            />
            {label && (
              <text x={c.x + 4} y={c.y + 13} className="pointer-events-none fill-foreground text-[11px]" fontWeight={c.header > 0 ? 600 : 400}>
                {label}
              </text>
            )}
            {showValue && (
              <text x={c.x + 4} y={c.y + 26} className="pointer-events-none fill-foreground text-[10px]" fillOpacity={0.7}>
                {formatValue(c.node.value, valueFormat)}
              </text>
            )}
          </g>
        );
      }),
    [cells, branches, selectedId, valueFormat],
  );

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
        {zoomed && (
          <g data-zoom-out="" className="cursor-pointer">
            <rect x={0} y={0} width={size.width} height={UP_BAND - 2} rx={3} fill="var(--color-muted)" />
            <text x={8} y={15} className="fill-foreground text-[11px]" fontWeight={600}>
              {fitLabel(`↑ ${focus.label} — ${formatValue(focus.value, valueFormat)}`, size.width - 16)}
            </text>
          </g>
        )}
        {shapes}
      </svg>
      {chart.overlay}
    </div>
  );
}

