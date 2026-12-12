// Plugin tabs opened on a resource. The plugin asks while a command the user
// ran is still executing and names a URI that command received; the shell
// opens the tab, asks the broker to keep that access for the tab
// (`broker.openResource`), and releases it when the tab closes
// (`broker.closeResource`). Grants are never persisted: a tab restored with
// the session shows its resource as not granted until the user reopens it.

import { AtomoError, type Disposable, type OpenViewTabOptions, type TabResource, type TabState, type WorkbenchService } from "@atomo/sdk";
import type { InvocationTracker } from "./invocations";
import type { KernelPort } from "./kernelPort";

export interface TabResourceDeps {
  /** The shell's own kernel port (the broker methods are shell-only). */
  kernel: KernelPort;
  invocations: InvocationTracker;
  /** The workbench model, once it exists. */
  workbench(): WorkbenchService | undefined;
  /** Subscribe to workbench changes. */
  onWorkbenchChange(listener: () => void): Disposable;
}

export class TabResourceService {
  /** Tab ID → grant ID of the access it holds. */
  private readonly grants = new Map<string, string>();
  private readonly sub: Disposable;

  constructor(private readonly deps: TabResourceDeps) {
    this.sub = deps.onWorkbenchChange(() => this.releaseClosed());
  }

  /**
   * Open `plugin`'s tab on `options.resource`. Throws `forbidden` unless a
   * gesture-run command of `plugin` is executing and received that URI.
   */
  open(plugin: string, options: OpenViewTabOptions & { resource: { uri: string; access: TabResource["access"] } }): string | undefined {
    const { uri, access } = options.resource;
    const invocation = this.deps.invocations.find(plugin, uri);
    if (!invocation) {
      throw new AtomoError("forbidden", `${plugin} can open a tab on ${uri} only from a command the user ran on it`);
    }
    const model = this.deps.workbench();
    if (!model) return undefined;
    const tabId = model.openTab({ ...options, resource: { uri, access } });
    if (tabId === undefined) return undefined;
    const tab = model.getState().tabs.find((t) => t.id === tabId);
    if (tab?.kind === "view" && tab.resource?.granted && tab.resource.uri === uri && (tab.resource.access === "write" || access === "read")) return tabId;
    const granting = this.deps.kernel.call<{ grantId: string }>("broker.openResource", { plugin, uri, access }).then(
      ({ grantId }) => this.granted(tabId, { uri, access, granted: true }, grantId),
      (e: unknown) => console.warn(`[atomo] ${plugin}: no access to ${uri} for its tab`, e),
    );
    // The broker only grants while the invocation is open on its side.
    invocation.hold(granting);
    return tabId;
  }

  /** Whether a tab currently holds a grant (tests, diagnostics). */
  grantOf(tabId: string): string | undefined {
    return this.grants.get(tabId);
  }

  dispose(): void {
    this.sub.dispose();
    for (const grantId of this.grants.values()) this.close(grantId);
    this.grants.clear();
  }

  private granted(tabId: string, resource: TabResource, grantId: string) {
    const model = this.deps.workbench();
    const tab = model?.getState().tabs.find((t) => t.id === tabId);
    if (!model || tab?.kind !== "view") {
      this.close(grantId);
      return;
    }
    const previous = this.grants.get(tabId);
    this.grants.set(tabId, grantId);
    if (previous) this.close(previous);
    model.setTabResource(tabId, resource);
  }

  private releaseClosed() {
    if (this.grants.size === 0) return;
    const open = new Set((this.deps.workbench()?.getState().tabs ?? []).map((t: TabState) => t.id));
    for (const [tabId, grantId] of this.grants) {
      if (open.has(tabId)) continue;
      this.grants.delete(tabId);
      this.close(grantId);
    }
  }

  private close(grantId: string) {
    void this.deps.kernel.call("broker.closeResource", { grantId }).catch(() => {});
  }
}
