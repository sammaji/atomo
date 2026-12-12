// What Treemap and Sunburst share: measuring the container, the focus (zoom)
// controlled or not, delegated pointer and keyboard handling, and the one
// tooltip. Shapes carry `data-id`; nothing is bound per node, so thousands of
// shapes cost one listener.

import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent, type PointerEvent, type ReactNode, type RefObject } from "react";
import { formatValue, indexTree, percentOf, type ChartNode, type HierarchyChartProps, type IndexedNode } from "./hierarchy";

export interface Size {
  width: number;
  height: number;
}

/** Used until the container is measured (server rendering, tests). */
export const FALLBACK_SIZE: Size = { width: 600, height: 400 };

const useIsoLayoutEffect = typeof window === "undefined" ? useEffect : useLayoutEffect;

export function useSize(ref: RefObject<HTMLElement | null>): Size {
  const [size, setSize] = useState<Size>(FALLBACK_SIZE);
  useIsoLayoutEffect(() => {
    const el = ref.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const measure = () => {
      const r = el.getBoundingClientRect();
      if (r.width > 0 && r.height > 0) setSize((s) => (s.width === Math.round(r.width) && s.height === Math.round(r.height) ? s : { width: Math.round(r.width), height: Math.round(r.height) }));
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [ref]);
  return size;
}

/** `data-zoom-out` marks the control that zooms out; it is not a node. */
export const ZOOM_OUT = Symbol("zoomOut");

function idAt(target: EventTarget | null): string | typeof ZOOM_OUT | null {
  let el = target as Element | null;
  while (el && typeof el.getAttribute === "function") {
    if (el.hasAttribute("data-zoom-out")) return ZOOM_OUT;
    const id = el.getAttribute("data-id");
    if (id !== null) return id;
    if (el.tagName === "svg") return null;
    el = el.parentNode as Element | null;
  }
  return null;
}

interface Hover {
  id: string;
  x: number;
  y: number;
}

export interface ChartState {
  containerRef: RefObject<HTMLDivElement | null>;
  size: Size;
  index: Map<string, IndexedNode>;
  focus: ChartNode;
  /** Zoom to `id` (a node with children) or out to the focus's parent (`null`). */
  zoom(id: string | null): void;
  svgProps: {
    tabIndex: number;
    onPointerMove(e: PointerEvent<SVGSVGElement>): void;
    onPointerLeave(): void;
    onClick(e: MouseEvent<SVGSVGElement>): void;
    onDoubleClick(e: MouseEvent<SVGSVGElement>): void;
    onKeyDown(e: KeyboardEvent<SVGSVGElement>): void;
  };
  /** The tooltip and the screen reader summary, drawn over the chart. */
  overlay: ReactNode;
}

export function useChartState(props: HierarchyChartProps): ChartState {
  const { root, focusId, onFocusChange, selectedId, onSelect, onActivate, valueFormat = "number" } = props;
  const containerRef = useRef<HTMLDivElement | null>(null);
  const size = useSize(containerRef);
  const index = useMemo(() => indexTree(root), [root]);
  const [innerFocus, setInnerFocus] = useState(root.id);
  const wanted = focusId ?? innerFocus;
  const focus = index.get(wanted)?.node ?? root;
  const [hover, setHover] = useState<Hover | null>(null);

  const zoom = useCallback(
    (id: string | null) => {
      const target = id ?? index.get(focus.id)?.parent ?? null;
      if (target === null || target === focus.id) return;
      if (focusId === undefined) setInnerFocus(target);
      onFocusChange?.(target);
    },
    [index, focus.id, focusId, onFocusChange],
  );

  const svgProps: ChartState["svgProps"] = {
    tabIndex: 0,
    onPointerMove(e) {
      const id = idAt(e.target);
      const box = containerRef.current?.getBoundingClientRect();
      if (typeof id !== "string" || !box) {
        if (hover) setHover(null);
        return;
      }
      setHover({ id, x: e.clientX - box.left, y: e.clientY - box.top });
    },
    onPointerLeave: () => setHover(null),
    onClick(e) {
      const id = idAt(e.target);
      if (id === null) return;
      // The zoom-out control, or the focus itself (the sunburst's center disk).
      if (id === ZOOM_OUT || id === focus.id) {
        zoom(null);
        return;
      }
      onSelect?.(id);
      if (index.get(id)?.node.children?.length) zoom(id);
    },
    onDoubleClick(e) {
      const id = idAt(e.target);
      if (typeof id === "string") onActivate?.(id);
    },
    onKeyDown(e) {
      if (e.key === "Enter") {
        e.preventDefault();
        onActivate?.(selectedId ?? focus.id);
      } else if (e.key === "Backspace" || e.key === "Escape") {
        if (focus.id === root.id) return;
        e.preventDefault();
        zoom(null);
      }
    },
  };

  const hovered = hover ? index.get(hover.id)?.node : undefined;
  const flipX = hover ? hover.x > size.width - 220 : false;
  const overlay = (
    <>
      {hover && hovered && (
        <div
          role="tooltip"
          className="pointer-events-none absolute z-10 max-w-[240px] rounded-md border bg-popover px-2 py-1 text-xs text-popover-foreground shadow-md"
          style={{ left: flipX ? undefined : hover.x + 12, right: flipX ? size.width - hover.x + 12 : undefined, top: hover.y + 12 }}
        >
          <div className="truncate font-medium">{hovered.label}</div>
          <div className="text-muted-foreground">
            {formatValue(hovered.value, valueFormat)}
            {hovered.id !== focus.id && ` · ${percentOf(hovered.value, focus.value)}`}
          </div>
          {hovered.detail && <div className="truncate text-muted-foreground">{hovered.detail}</div>}
        </div>
      )}
      <div className="sr-only" aria-live="polite">
        {`${focus.label}: ${formatValue(focus.value, valueFormat)}`}
      </div>
    </>
  );

  return { containerRef, size, index, focus, zoom, svgProps, overlay };
}

/** Text that fits `px` at about `charPx` per character, with an ellipsis; empty when nothing fits. */
export function fitLabel(text: string, px: number, charPx = 6.5): string {
  const n = Math.floor(px / charPx);
  if (n < 3) return "";
  return text.length <= n ? text : `${text.slice(0, n - 1)}…`;
}
