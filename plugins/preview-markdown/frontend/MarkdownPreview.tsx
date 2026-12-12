// The Markdown previewer: fetches the file whole (the previewer's `maxSize`
// keeps it small; a GET without Range is served whole up to 32 MiB) and
// renders it with `@atomo/ui`'s `Markdown` in-realm. If the webview refuses to
// fetch the capability URL, the source is shown as plain text by the engine
// in a sandboxed iframe.

import { useEffect, useState } from "react";
import { usePluginContext, previewerProps, type PreviewerProps, type ViewProps } from "@atomo/sdk";
import { Markdown, Spinner } from "@atomo/ui";

export default function MarkdownPreview({ props }: ViewProps) {
  const p = previewerProps(props);
  return p ? <Preview key={p.url} {...p} /> : null;
}

function Preview({ url, entry, surface }: PreviewerProps) {
  const ctx = usePluginContext();
  const [text, setText] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    const ctl = new AbortController();
    fetch(url, { signal: ctl.signal })
      .then((r) => (r.ok ? r.text() : Promise.reject(new Error(`HTTP ${r.status}`))))
      .then(setText, () => !ctl.signal.aborted && setFailed(true));
    return () => ctl.abort();
  }, [url]);
  if (failed) return <iframe className="size-full border-0 bg-background" src={url} sandbox="" title={entry.name} referrerPolicy="no-referrer" />;
  if (text === null) {
    return (
      <div className="flex h-full items-center justify-center">
        <Spinner size="m" label="Loading" />
      </div>
    );
  }
  // A preview never navigates: web links are copied, anything else is ignored.
  const onLinkClick = (href: string) => {
    if (!/^(https?:\/\/|mailto:)/i.test(href.trim())) return;
    void navigator.clipboard
      ?.writeText(href)
      .then(() => ctx.ui.notify({ kind: "info", message: "Link copied", detail: href, timeoutMs: 2500 }))
      .catch(() => ctx.ui.notify({ kind: "info", message: href }));
  };
  return <Markdown source={text} onLinkClick={onLinkClick} compact={surface === "pane"} className="h-full" aria-label={entry.name} />;
}
