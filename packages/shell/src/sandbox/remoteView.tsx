// The host side of a sandboxed view: mounts a Remote DOM root
// in the plugin's sandbox and renders the received tree with the host face of
// `@atomo/ui`. It lives inside the slot's attributed error boundary; a dead
// sandbox or an invalid update throws there, so the plugin's area shows the
// error card, and nothing a plugin renders leaves its slot rectangle.

import { useEffect, useState, useSyncExternalStore, type ComponentType } from "react";
import { RemoteRootRenderer } from "@remote-dom/react/host";
import type { ViewProps } from "@atomo/sdk";
import { createHostComponents } from "@atomo/ui/remote-host";
import type { SandboxHost } from "./host";
import type { RemoteRoot } from "./sandbox";

let components: ReturnType<typeof createHostComponents> | null = null;
const hostComponents = () => (components ??= createHostComponents());

const noRoot = { subscribe: () => () => {}, getError: () => null as Error | null };

export function createRemoteView(host: SandboxHost, plugin: string, viewId: string): ComponentType<ViewProps> {
  const subscribeHost = (cb: () => void) => {
    const d = host.onDidChange((id) => id === plugin && cb());
    return () => d.dispose();
  };
  const currentSandbox = () => host.sandbox(plugin);
  function RemoteView({ slot, props }: ViewProps) {
    const [root, setRoot] = useState<RemoteRoot | null>(null);
    const [mountError, setMountError] = useState<Error | null>(null);
    const sandbox = useSyncExternalStore(subscribeHost, currentSandbox);
    useEffect(() => {
      if (!sandbox?.alive) return;
      let mounted: RemoteRoot | null = null;
      let cancelled = false;
      sandbox.mountView(viewId, props, slot).then(
        (r) => {
          if (cancelled) r.unmount();
          else setRoot((mounted = r));
        },
        (e: unknown) => !cancelled && setMountError(e instanceof Error ? e : new Error(String(e))),
      );
      return () => {
        cancelled = true;
        mounted?.unmount();
        setRoot(null);
      };
      // Props updates go through `view.update`, not a remount.
      // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [sandbox]);
    useEffect(() => {
      root?.update(props);
    }, [root, props]);
    const source = root ?? noRoot;
    const error = useSyncExternalStore(source.subscribe, source.getError);
    if (!sandbox?.alive) throw new Error(`${plugin} ${sandbox?.deathReason ?? host.deathReason(plugin) ?? "is not running"}`);
    if (error) throw error;
    if (mountError) throw mountError;
    if (!root) return null;
    return (
      <div className="shell-remote-root" data-plugin={plugin} data-view={viewId} data-slot={slot}>
        <RemoteRootRenderer receiver={root.receiver} components={hostComponents()} />
      </div>
    );
  }
  RemoteView.displayName = `RemoteView(${viewId})`;
  return RemoteView;
}
