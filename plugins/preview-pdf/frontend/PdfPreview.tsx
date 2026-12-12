// The PDF previewer: the capability URL in an `<iframe sandbox="">` (opaque
// origin, no scripts), shown by the engine's built-in PDF viewer:
//
// | Engine | Result |
// |---|---|
// | WKWebView (macOS) | Renders inline (PDFKit) |
// | WebView2 (Windows) | Renders inline with the Chromium PDF viewer, unless policy disables it |
// | WebKitGTK (Linux) | No built-in viewer: shows the fallback below |
//
// Unverified: the frame is sandboxed twice (the attribute, and the `sandbox`
// CSP every atomo-fs response carries), and some engines refuse to run their
// PDF viewer in a sandboxed document. So "Open Externally" is always one click
// away. No pdf.js is shipped; Linux (and any engine without a viewer) gets
// the fallback.

import { usePluginContext, previewerProps, type PreviewerProps, type ViewProps } from "@atomo/sdk";
import { Button, EmptyState } from "@atomo/ui";

/** Engines with a built-in PDF viewer that works in a sandboxed iframe. */
export function hasPdfViewer(platform: string): boolean {
  return platform === "macos" || platform === "windows";
}


export default function PdfPreview({ props }: ViewProps) {
  const p = previewerProps(props);
  return p ? <Pdf {...p} /> : null;
}

function Pdf({ uri, url, entry, surface }: PreviewerProps) {
  const ctx = usePluginContext();
  const local = uri.startsWith("file:");
  const openExternally = () => void ctx.commands.execute("atomo.os.open", {}, { source: "pointer", resources: [uri] }).catch(() => {});
  if (hasPdfViewer(ctx.env.platform)) {
    return (
      <div className="flex h-full min-h-0 flex-col">
        <iframe className="min-h-0 w-full flex-1 border-0 bg-muted" src={url} sandbox="" title={entry.name} referrerPolicy="no-referrer" />
        {local && surface !== "pane" && (
          <div className="flex justify-end border-t px-2 py-1">
            <Button size="s" variant="ghost" icon="external" onPress={openExternally}>
              Open in Default App
            </Button>
          </div>
        )}
      </div>
    );
  }
  return (
    <EmptyState
      icon="document"
      title="No built-in PDF viewer"
      description="This system can’t show PDFs inline."
      actions={
        local ? (
          <Button size="s" icon="external" onPress={openExternally}>
            Open in Default App
          </Button>
        ) : undefined
      }
    />
  );
}
