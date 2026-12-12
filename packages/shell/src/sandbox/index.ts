// The frontend sandbox as the shell's boot code wires it: the DOM
// containers (frames, fallback workers) and the host bound to a `Shell`.

import { createUiApi } from "../host/uiApi";
import type { KernelPort } from "../core/kernelPort";
import type { Shell } from "../shell";
import { createFrameContainer, createWorkerContainer, type SandboxContainer } from "./containers";
import { SandboxHost } from "./host";
import { createRemoteView } from "./remoteView";
import type { WatchdogOptions } from "./sandbox";
import workerLoader from "./worker-loader.js?raw";

export { SandboxHost } from "./host";
export type { SandboxMode } from "./containers";

let parent: HTMLElement | null = null;
function sandboxParent(): HTMLElement {
  if (!parent || !parent.isConnected) {
    parent = document.createElement("div");
    parent.id = "atomo-sandboxes";
    parent.setAttribute("aria-hidden", "true");
    document.body.appendChild(parent);
  }
  return parent;
}

export interface DomSandboxOptions {
  kernel: KernelPort;
  watchdog?: WatchdogOptions;
}

/** The sandbox host of a window, with real frames and workers. */
export function createDomSandboxHost(shell: Shell, opts: DomSandboxOptions): SandboxHost {
  // Once per frame, but never stalled by an occluded window (rAF doesn't fire there).
  const frame = (fn: () => void) => {
    let done = false;
    const run = () => {
      if (done) return;
      done = true;
      fn();
    };
    requestAnimationFrame(run);
    setTimeout(run, 50);
  };
  return new SandboxHost({
    registry: shell.registry,
    settings: shell.settings,
    context: shell.context,
    commands: shell.commands,
    views: shell.views,
    workbench: shell.workbench,
    kernel: opts.kernel,
    env: shell.env,
    ui: (plugin) => createUiApi(shell.uiDeps(), plugin),
    remoteView: createRemoteView,
    onCrash: (plugin, reason) => shell.host.fail(plugin, reason),
    containers: {
      frame: (url): Promise<SandboxContainer> => createFrameContainer(url, sandboxParent()),
      worker: () => createWorkerContainer(workerLoader),
    },
    windows: shell.env.platform === "windows",
    watchdog: opts.watchdog,
    schedule: frame,
    openResourceTab: (plugin, options) => shell.tabResources.open(plugin, options),
    invocationsSettled: (plugin) => shell.invocations.settled(plugin),
  });
}
