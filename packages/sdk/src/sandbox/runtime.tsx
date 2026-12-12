// The worker side of a sandboxed frontend half: connects the
// plugin module to the host over the MessagePort it was handed, builds `ctx`
// from the port transport, and renders registered views into Remote DOM roots
// whose mutations stream to the host's receiver.

import "@remote-dom/core/polyfill";
import "@remote-dom/react/polyfill";
import { BatchingRemoteConnection, RemoteRootElement } from "@remote-dom/core/elements";
import { Component, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { createPluginContext } from "../plugin";
import { PluginContextProvider } from "../react";
import type { Invocation, PluginContext, PluginModule, ViewProps } from "../types";
import { AtomoError } from "../types";
import { SandboxChannel } from "./channel";
import { SANDBOX_PROTOCOL, toWireError, type SandboxInit } from "./protocol";
import { createPortTransport } from "./transport";

const ROOT_TAG = "remote-root";
if (!customElements.get(ROOT_TAG)) customElements.define(ROOT_TAG, RemoteRootElement);

class ViewBoundary extends Component<{ onError(e: unknown): void; children: ReactNode }, { failed: boolean }> {
  override state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  override componentDidCatch(error: unknown) {
    this.props.onError(error);
  }
  override render() {
    return this.state.failed ? null : this.props.children;
  }
}

interface MountedView {
  root: Root;
  viewId: string;
  render(props: ViewProps["props"]): void;
}

/** Start a plugin inside its worker. Called by the worker loader via `definePlugin`. */
export function startSandbox(module: PluginModule, port: MessagePort, init: SandboxInit): void {
  const channel = new SandboxChannel(port);
  if (init.protocol !== SANDBOX_PROTOCOL) {
    console.error(`[atomo] sandbox protocol ${init.protocol} is not ${SANDBOX_PROTOCOL}`);
  }
  const port$ = createPortTransport(channel, init);
  const ctx: PluginContext = createPluginContext(port$.transport);
  const roots = new Map<number, MountedView>();

  const mount = (rootId: number, viewId: string, slot: string, props: ViewProps["props"]) => {
    const View = port$.view(viewId);
    if (!View) throw new AtomoError("not_found", `${init.plugin.id} did not register ${viewId}`);
    const el = document.createElement(ROOT_TAG) as RemoteRootElement;
    const connection = new BatchingRemoteConnection({
      mutate: (records) => channel.post({ t: "mutate", root: rootId, records: channel.encode(records) as unknown[] }),
      call: () => undefined,
    });
    el.connect(connection);
    const root = createRoot(el as unknown as Element);
    const onError = (e: unknown) => channel.post({ t: "viewError", root: rootId, error: toWireError(e) });
    const view: MountedView = {
      root,
      viewId,
      render: (p) =>
        root.render(
          <ViewBoundary onError={onError}>
            <PluginContextProvider ctx={ctx}>
              <View viewId={viewId} slot={slot} props={p} />
            </PluginContextProvider>
          </ViewBoundary>,
        ),
    };
    view.render(props);
    roots.set(rootId, view);
  };

  channel.setHandlers({
    async call(op, params) {
      const p = (params ?? {}) as Record<string, unknown>;
      switch (op) {
        case "activate":
          await module.activate(ctx);
          return null;
        case "deactivate":
          try {
            await module.deactivate?.();
          } finally {
            for (const v of roots.values()) v.root.unmount();
            roots.clear();
            port$.disposeAll();
          }
          return null;
        case "command.invoke": {
          const handler = port$.command(String(p.id));
          if (!handler) throw new AtomoError("not_found", `${String(p.id)} has no handler in ${init.plugin.id}`);
          return await handler(p.args ?? {}, p.invocation as Invocation);
        }
        case "view.mount":
          mount(Number(p.root), String(p.viewId), typeof p.slot === "string" ? p.slot : "", p.props as ViewProps["props"]);
          return null;
        case "view.update":
          roots.get(Number(p.root))?.render(p.props as ViewProps["props"]);
          return null;
        case "view.unmount": {
          const v = roots.get(Number(p.root));
          roots.delete(Number(p.root));
          v?.root.unmount();
          return null;
        }
        default:
          throw new AtomoError("not_found", `unknown call ${String(op)}`);
      }
    },
    push: (m) => port$.push(m),
  });
  channel.post({ t: "hello", protocol: SANDBOX_PROTOCOL });
}
