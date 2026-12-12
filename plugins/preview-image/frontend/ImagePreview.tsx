// The image previewer. The picture is always an `<img>` whose `src` is the
// capability URL (or a thumbnail URL): never inline SVG markup, so an SVG
// can't run scripts or fetch anything. Fit-to-view by default; "Actual size"
// (or a double-click) shows device pixels 1:1 and scrolls.

import { useEffect, useState } from "react";
import { useEvent, usePluginContext, previewerProps, type PreviewerProps, type ThumbResult, type ThumbsReadyEvent, type ViewProps } from "@atomo/sdk";
import { EmptyState, IconButton, Spinner, Text, cn } from "@atomo/ui";
import { decodesNatively, formatDimensions } from "./formats";

const THUMB_SIZE = 1024;

type Source = { kind: "original"; src: string } | { kind: "thumbnail"; src: string | null } | { kind: "failed" };


export default function ImagePreview({ props }: ViewProps) {
  const p = previewerProps(props);
  return p ? <Image {...p} /> : null;
}

function Image({ uri, url, entry, surface }: PreviewerProps) {
  const ctx = usePluginContext();
  const [source, setSource] = useState<Source>(() =>
    decodesNatively(entry.name, entry.size, ctx.env.platform) ? { kind: "original", src: url } : { kind: "thumbnail", src: null },
  );
  const [dims, setDims] = useState<{ width: number; height: number } | null>(null);
  const [actual, setActual] = useState(false);
  const wantsThumb = source.kind === "thumbnail" && source.src === null;

  // Fallback: the 1024px thumbnail (decoded by atomo.thumbnails, outside this realm).
  useEffect(() => {
    if (!wantsThumb) return;
    let live = true;
    ctx.kernel
      .call<ThumbResult[]>("thumbnails.request", { uris: [uri], size: THUMB_SIZE, scale: 1, priority: 2 })
      .then(([r]) => {
        if (!live || !r) return;
        if (r.state === "ready" && r.url) setSource({ kind: "thumbnail", src: r.url });
        else if (r.state === "none") setSource({ kind: "failed" });
      })
      .catch(() => live && setSource({ kind: "failed" }));
    return () => {
      live = false;
    };
  }, [ctx, uri, wantsThumb]);
  useEvent(["thumbnails.ready"], (e) => {
    if (!wantsThumb) return;
    const item = (e.payload as ThumbsReadyEvent | undefined)?.items?.find((i) => i.uri === uri && i.size === THUMB_SIZE);
    if (!item) return;
    setSource(item.state === "ready" && item.url ? { kind: "thumbnail", src: item.url } : { kind: "failed" });
  });

  const onLoad = (e: React.SyntheticEvent<HTMLImageElement>) => {
    const img = e.currentTarget;
    if (source.kind !== "original") return;
    setDims({ width: img.naturalWidth, height: img.naturalHeight });
    // For the inspector's property list; a hint, not a contract.
    void ctx.events.publish("preview-image.dimensions", { uri, width: img.naturalWidth, height: img.naturalHeight }).catch(() => {});
  };
  const onError = () => setSource((s) => (s.kind === "original" ? { kind: "thumbnail", src: null } : { kind: "failed" }));

  if (source.kind === "failed") return <EmptyState icon="image" title="Can’t show this image" description="Its format isn’t supported here." />;
  if (!source.src) {
    return (
      <div className="flex h-full items-center justify-center">
        <Spinner size="m" label="Loading image" />
      </div>
    );
  }
  const compact = surface === "pane";
  return (
    <div className="relative flex h-full min-h-0 flex-col bg-muted/40">
      <div
        className={cn(
          "flex min-h-0 flex-1 p-3",
          actual ? "cursor-zoom-out overflow-auto" : "items-center justify-center overflow-hidden",
          !actual && !compact && "cursor-zoom-in",
        )}
        onDoubleClick={() => !compact && setActual((a) => !a)}
      >
        <img
          src={source.src}
          alt={entry.name}
          decoding="async"
          draggable={false}
          onLoad={onLoad}
          onError={onError}
          className={cn("rounded-sm shadow-sm", actual ? "m-auto max-w-none flex-none" : "max-h-full max-w-full object-contain")}
          style={actual && dims ? { width: dims.width / devicePixelRatio, height: dims.height / devicePixelRatio } : undefined}
        />
      </div>
      <div className={cn("flex items-center justify-between gap-2 px-2", compact ? "absolute bottom-1 left-1 rounded bg-background/80 px-1.5" : "h-8 border-t bg-background")}>
        <Text size="xs" tone="muted" className="tabular-nums">
          {dims ? formatDimensions(dims.width, dims.height) : source.kind === "thumbnail" ? "Thumbnail" : ""}
        </Text>
        {!compact && source.kind === "original" && (
          <IconButton size="s" icon={actual ? "zoom-out" : "zoom-in"} label={actual ? "Zoom to Fit" : "Actual Size"} onPress={() => setActual((a) => !a)} />
        )}
      </div>
    </div>
  );
}
