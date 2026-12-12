// The media previewer: native `<video>`/`<audio>` with native controls,
// streaming the capability URL with Range requests (the protocol handler
// serves at most 1 MiB per response). Codecs the engine lacks (MKV/AVI on
// WebKit, HEVC on some Linux builds…) end in "can't play" + Open externally.

import { useState } from "react";
import { usePluginContext, previewerProps, type PreviewerProps, type ViewProps } from "@atomo/sdk";
import { Button, EmptyState, Icon, cn } from "@atomo/ui";
import { isAudio } from "./kind";


export default function MediaPreview({ props }: ViewProps) {
  const p = previewerProps(props);
  return p ? <Media {...p} /> : null;
}

function Media({ uri, url, entry, mime, surface }: PreviewerProps) {
  const ctx = usePluginContext();
  const [failed, setFailed] = useState(false);
  const audio = isAudio(mime, entry.name);
  if (failed) {
    return (
      <EmptyState
        icon={audio ? "audio" : "video"}
        title="Can’t play this format here"
        description="The system’s media engine doesn’t support it."
        actions={
          uri.startsWith("file:") ? (
            <Button size="s" icon="external" onPress={() => void ctx.commands.execute("atomo.os.open", {}, { source: "pointer", resources: [uri] }).catch(() => {})}>
              Open in Default App
            </Button>
          ) : undefined
        }
      />
    );
  }
  // Autoplay only in Quick Look, where the user asked for this one item.
  const autoPlay = surface === "quicklook";
  return (
    <div className={cn("flex h-full min-h-0 flex-col items-center justify-center gap-4", audio ? "p-4" : "bg-black")}>
      {audio ? (
        <>
          <div className="flex size-24 items-center justify-center rounded-2xl bg-muted text-audio">
            <Icon name="music" size={40} />
          </div>
          <audio src={url} controls preload="metadata" autoPlay={autoPlay} onError={() => setFailed(true)} className="w-full max-w-md" />
        </>
      ) : (
        <video src={url} controls preload="metadata" playsInline autoPlay={autoPlay} onError={() => setFailed(true)} className="size-full object-contain" />
      )}
    </div>
  );
}
