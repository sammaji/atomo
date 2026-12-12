// atomo.palette: the command palette, with federated, prefix-routed providers.
//
// Providers are contributions to `atomo.palette/providers` ({id, prefix,
// title}); their behaviour is registered at runtime through the service
// `atomo.palette/registry@1`:
//
//   const palette = await ctx.services.get<PaletteRegistry>("atomo.palette/registry@1");
//   ctx.track(palette.registerProvider("acme.bookmarks", { provide: (query, signal) => [...] }));

import { definePlugin, toDisposable, type Disposable, type OverlayHandle, type PaletteProviderContribution, type PluginContext } from "@atomo/sdk";
import type { PaletteProvider } from "./model";
import { Palette } from "./Palette";
import { commandsProvider, foldersProvider, tabsProvider } from "./providers";
import { Recents } from "./recents";

export type { PaletteItem, PaletteProvider } from "./model";

export interface PaletteRegistry {
  registerProvider(id: string, impl: PaletteProvider): Disposable;
  /** Open the palette with `prefix` already typed. */
  open(prefix?: string): void;
}

export default definePlugin({
  async activate(ctx: PluginContext) {
    const impls = new Map<string, PaletteProvider>();
    const recentLimit = () => {
      const n = ctx.settings.get<number>("palette.recentLimit");
      return typeof n === "number" && n >= 0 ? n : 30;
    };
    const recents = new Recents(ctx, "recents", recentLimit, (a, b) => a.replace(/\/$/, "") === b.replace(/\/$/, ""));
    const mru = new Recents(ctx, "commandsMru", () => 20);
    await Promise.all([recents.load(), mru.load()]);

    // Record the active tab's location as it changes.
    let last = "";
    const record = () => {
      const s = ctx.workbench.getState();
      const tab = s.tabs.find((t) => t.id === s.activeTabId);
      const loc = tab?.kind === "location" ? tab.uri : undefined;
      if (loc && loc !== last) {
        last = loc;
        recents.push(loc);
      }
    };
    ctx.track(ctx.workbench.onDidChange(record));
    record();

    const registerProvider = (id: string, impl: PaletteProvider): Disposable => {
      if (impls.has(id)) throw new Error(`palette provider ${id} is already registered`);
      impls.set(id, impl);
      return ctx.track(toDisposable(() => impls.get(id) === impl && impls.delete(id)));
    };
    registerProvider("atomo.palette.commands", commandsProvider(ctx, mru));
    registerProvider("atomo.palette.folders", foldersProvider(ctx, recents));
    registerProvider("atomo.palette.tabs", tabsProvider(ctx, recents));

    const providers = () =>
      ctx.registry
        .contributions<PaletteProviderContribution[]>("atomo.palette/providers")
        .flatMap((c) => (Array.isArray(c.value) ? c.value : []))
        .filter((p) => ctx.context.evaluate(p.when));

    let current: OverlayHandle | null = null;
    const open = (prefix = "") => {
      current?.close();
      current = ctx.ui.openOverlay(
        Palette,
        {
          initial: prefix,
          providers,
          impl: (id: string) => impls.get(id),
          onError: (provider: string, e: unknown) => ctx.log.warn(`provider ${provider} failed`, e),
        },
        { placement: "top", size: "medium", label: "Command palette" },
      );
    };

    const registry: PaletteRegistry = { registerProvider, open };
    ctx.services.provide("atomo.palette/registry@1", registry);

    const noResources = { resources: "none" as const };
    ctx.commands.register<{ prefix?: unknown } | undefined>("atomo.palette.show", (args) => open(typeof args?.prefix === "string" ? args.prefix : ""), noResources);
    ctx.commands.register("atomo.palette.showCommands", () => open(">"), noResources);
    ctx.commands.register("atomo.palette.goToFolder", () => open("/"), noResources);
    ctx.commands.register("atomo.palette.showTabs", () => open("@"), noResources);
    ctx.commands.register("atomo.palette.clearRecents", () => {
      recents.clear();
      ctx.ui.notify({ kind: "success", message: "Recent locations cleared" });
    }, noResources);
  },
});
