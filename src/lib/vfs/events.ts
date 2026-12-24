import { listen } from "@tauri-apps/api/event";

import type { FsEvent } from "./types";

/** Subscribes to coalesced `FsEvent` batches. Returns an unsubscribe function. */
export function onFsEvents(cb: (events: FsEvent[]) => void): () => void {
  let unlistened = false;
  let unlisten: (() => void) | undefined;

  listen<FsEvent[]>("atomo://fs", (event) => cb(event.payload)).then((fn) => {
    if (unlistened) {
      fn();
    } else {
      unlisten = fn;
    }
  });

  return () => {
    unlistened = true;
    unlisten?.();
  };
}
