// Boot: handshake, bootstrap payload, when engine, `onStartup` plugins
// (workbench model, theme, layout) before first paint, then the root layout.
// `onStartupFinished` plugins activate when the browser is idle.

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { loadWhenEngine } from "@atomo/when";
import whenWasmUrl from "@atomo/when/wasm/atomo_when.wasm?url";
import "@atomo/ui/styles.css";
import "./styles.css";
import type { Bootstrap } from "@atomo/sdk";
import { boot, kernelPort } from "./kernel";
import { discoverFrontendModules, prefetchFirstPaint } from "./host/modules";
import { App } from "./App";
import { ListingStore } from "./listing/store";
import { Shell } from "./shell";
import { FatalScreen, RootErrorBoundary, installGlobalErrorReporting, kernelReady, reportError } from "./fatal";

/** Follow the OS scheme until the theming plugin takes over (no flash of the wrong scheme). */
function applySystemScheme() {
  const dark = typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: dark)").matches;
  document.documentElement.classList.add(dark ? "dark" : "light");
}

async function start() {
  installGlobalErrorReporting();
  applySystemScheme();
  const root = createRoot(document.getElementById("root")!);
  const loaders = discoverFrontendModules();
  prefetchFirstPaint(loaders);
  // The engine needs no kernel: compile it while the handshake is in flight.
  const engineReady = loadWhenEngine(new URL(whenWasmUrl, location.href)).catch((e) => {
    console.error("[atomo] when engine failed to load; when-clauses are ignored", e);
    return null;
  });
  try {
    const hello = await boot();
    kernelReady();
    const [bootstrap, engine] = await Promise.all([kernelPort.call<Bootstrap>("kernel.bootstrap", {}), engineReady]);
    const shell = new Shell({
      hello,
      bootstrap,
      kernel: kernelPort,
      engine,
      loaders,
      createListing: () => new ListingStore(),
      // Third-party frontend halves run in sandboxes; their kernel calls relay with `asPlugin`.
      loadSandboxHost: (s) => import("./sandbox").then((m) => m.createDomSandboxHost(s, { kernel: kernelPort })),
    });
    shell.start();
    // Before first paint: workbench model, theme, layout, and the location
    // view of the restored tab (`onLocationView:<id>`).
    await shell.host.activateByEvent("onStartup");
    const shown = new Set(shell.workbench.getState().tabs.flatMap((t) => (t.kind === "location" ? [t.viewMode] : [])));
    await Promise.allSettled(
      shell.registry
        .items<{ id: string }>("atomo.workbench/locationViews")
        .filter((v) => shown.has(v.value.id))
        .map((v) => shell.host.activate(v.plugin, `onLocationView:${v.value.id}`)),
    );
    root.render(
      <StrictMode>
        <RootErrorBoundary>
          <App shell={shell} />
        </RootErrorBoundary>
      </StrictMode>,
    );
    const idle = (cb: () => void) => ("requestIdleCallback" in window ? window.requestIdleCallback(cb, { timeout: 2000 }) : setTimeout(cb, 200));
    requestAnimationFrame(() =>
      idle(() => {
        void shell.host.activateByEvent("onStartupFinished");
        // A warm spare keeps the first sandboxed view fast.
        if (shell.host.frontendPlugins().some((p) => p.frontend === "sandbox")) void shell.loadSandboxes()?.then((h) => h.warm());
      }),
    );
  } catch (e) {
    reportError("boot", e);
    root.render(<FatalScreen error={e} />);
  }
}

void start();
