// Where a sandboxed half's worker lives:
//
// - `frame` (the default): a hidden `<iframe sandbox="allow-scripts">` from the
//   `atomo-plugin` protocol (opaque origin, CSP without network) whose
//   bootstrap starts a dedicated worker from a `blob:` URL;
// - `worker` (the fallback): a dedicated worker the shell
//   creates itself, whose loader tames the global scope before plugin code.
//
// Both speak the loader's control vocabulary (`frame-bootstrap.js`,
// `worker-loader.js`); plugin traffic goes over the MessagePort the host
// transfers to the worker, never through the frame.

import type { SandboxInit } from "@atomo/sdk/sandbox-protocol";

export type SandboxMode = "frame" | "worker";

export interface SandboxContainer {
  readonly mode: SandboxMode;
  /** Frame containers: whether the engine can start workers inside the opaque-origin frame. */
  readonly workers?: { ok: boolean; error: string | null };
  /** Start the plugin's worker; `port` is transferred to it. Resolves once the loader started the plugin. */
  load(code: string, init: SandboxInit, port: MessagePort, name: string): Promise<void>;
  /** Hard kill: the worker is terminated and the frame removed. */
  terminate(): void;
}

export class SpawnError extends Error {
  constructor(
    message: string,
    /** The engine could not start a worker in this container at all. */
    readonly unsupported: boolean,
  ) {
    super(message);
  }
}

type Control = { type: string; error?: string | null; workers?: boolean };

/** Waits for loader control messages; rejects on failure or timeout. */
function waitForStart(on: (listener: (m: Control) => void) => () => void, timeoutMs: number): Promise<void> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      off();
      reject(new SpawnError(`the sandbox did not start within ${timeoutMs} ms`, false));
    }, timeoutMs);
    const off = on((m) => {
      if (m.type === "started") {
        clearTimeout(timer);
        off();
        resolve();
      } else if (m.type === "spawnFailed" || m.type === "workerError" || m.type === "failed") {
        clearTimeout(timer);
        off();
        reject(new SpawnError(m.error ?? m.type, m.type === "spawnFailed"));
      }
    });
  });
}

class Listeners {
  private set = new Set<(m: Control) => void>();
  on = (l: (m: Control) => void) => {
    this.set.add(l);
    return () => void this.set.delete(l);
  };
  emit(m: Control) {
    for (const l of [...this.set]) l(m);
  }
}

/** Create a sandbox frame and wait for its bootstrap. */
export function createFrameContainer(url: string, parent: HTMLElement, timeoutMs = 5000): Promise<SandboxContainer> {
  const iframe = document.createElement("iframe");
  iframe.setAttribute("sandbox", "allow-scripts");
  iframe.setAttribute("allow", "");
  iframe.setAttribute("referrerpolicy", "no-referrer");
  iframe.setAttribute("aria-hidden", "true");
  iframe.setAttribute("tabindex", "-1");
  iframe.title = "plugin sandbox";
  iframe.className = "shell-sandbox-frame";
  iframe.src = url;
  const listeners = new Listeners();
  let control: MessagePort | null = null;
  let dead = false;
  let workers: { ok: boolean; error: string | null } | undefined;

  const ready = new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => {
      window.removeEventListener("message", onHello);
      reject(new SpawnError(`sandbox frame ${url} did not load within ${timeoutMs} ms`, false));
    }, timeoutMs);
    // The frame announces itself; only a message from *this* frame's window counts.
    function onHello(e: MessageEvent) {
      if (e.source !== iframe.contentWindow || (e.data as { type?: unknown })?.type !== "atomo.sandbox.hello") return;
      window.removeEventListener("message", onHello);
      const channel = new MessageChannel();
      control = channel.port1;
      control.onmessage = (m: MessageEvent<Control>) => {
        if (m.data?.type === "ready") {
          clearTimeout(timer);
          workers = { ok: m.data.workers === true, error: m.data.error ?? null };
          resolve();
        }
        listeners.emit(m.data ?? { type: "" });
      };
      iframe.contentWindow!.postMessage({ type: "atomo.sandbox.init" }, "*", [channel.port2]);
    }
    window.addEventListener("message", onHello);
  });
  parent.appendChild(iframe);

  const container: SandboxContainer = {
    mode: "frame",
    get workers() {
      return workers;
    },
    load(code, init, port, name) {
      if (dead || !control) return Promise.reject(new SpawnError("sandbox frame is gone", false));
      const started = waitForStart(listeners.on, 10_000);
      control.postMessage({ type: "load", code, init, name }, [port]);
      return started;
    },
    terminate() {
      if (dead) return;
      dead = true;
      try {
        control?.postMessage({ type: "terminate" });
      } catch {
        /* closed */
      }
      control?.close();
      iframe.remove();
    },
  };
  return ready.then(
    () => container,
    (e) => {
      container.terminate();
      throw e;
    },
  );
}

/** The fallback: a dedicated worker created by the shell; `loader` tames its globals first. */
export function createWorkerContainer(loader: string): SandboxContainer {
  let worker: Worker | null = null;
  const listeners = new Listeners();
  return {
    mode: "worker",
    load(code, init, port, name) {
      const url = URL.createObjectURL(new Blob([loader, "\n", code], { type: "text/javascript" }));
      try {
        worker = new Worker(url, { type: "module", name });
      } catch (e) {
        URL.revokeObjectURL(url);
        return Promise.reject(new SpawnError(String(e), true));
      }
      worker.onmessage = (e: MessageEvent<Control>) => {
        URL.revokeObjectURL(url);
        listeners.emit(e.data ?? { type: "" });
      };
      worker.onerror = (e) => {
        URL.revokeObjectURL(url);
        e.preventDefault();
        listeners.emit({ type: "workerError", error: e.message || "worker error" });
      };
      const started = waitForStart(listeners.on, 10_000);
      worker.postMessage({ type: "load", init }, [port]);
      return started;
    },
    terminate() {
      worker?.terminate();
      worker = null;
    },
  };
}
