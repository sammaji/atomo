// The palette's own providers: commands (>), folders (/), tabs and recents (@).

import { AtomoError, basename, displayUri, parseLocationInput, sameLocation, type PluginContext, type TabContribution } from "@atomo/sdk";
import type { PaletteItem, PaletteProvider } from "./model";
import type { Recents } from "./recents";

export function commandsProvider(ctx: PluginContext, mru: Recents): PaletteProvider {
  return {
    provide() {
      const recent = mru.list();
      const items: PaletteItem[] = [];
      const names = new Map(ctx.registry.snapshot().plugins.map((p) => [p.id, p.displayName || p.id]));
      for (const c of ctx.commands.all()) {
        if (c.hidden || c.id.startsWith("atomo.palette.show")) continue;
        const mruIndex = recent.indexOf(c.id);
        items.push({
          id: c.id,
          label: c.category ? `${c.category}: ${c.title}` : c.title,
          icon: c.icon ?? "command",
          shortcut: ctx.commands.keybindingLabel(c.id),
          attribution: names.get(c.plugin) ?? c.plugin,
          disabled: !ctx.commands.isEnabled(c.id),
          boost: mruIndex >= 0 ? recent.length - mruIndex : 0,
          run: async () => {
            mru.push(c.id);
            await ctx.commands.execute(c.id, undefined, { source: "palette" }).catch(() => {
              /* the shell reports failures of user gestures */
            });
          },
        });
      }
      return items;
    },
  };
}

type StatResult = { kind?: string; isDirectory?: boolean; type?: string } | null;

/** `vfs.stat`: the entry, `null` if it doesn't exist, `undefined` if the method isn't there (yet). */
async function stat(ctx: PluginContext, uri: string): Promise<StatResult | undefined> {
  try {
    return (await ctx.kernel.call<StatResult>("vfs.stat", { uri })) ?? {};
  } catch (e) {
    const code = e instanceof AtomoError ? e.code : (e as { code?: string })?.code;
    const message = String((e as { message?: string })?.message ?? "");
    if (code === "not_found" && !/no such method/i.test(message)) return null;
    return undefined;
  }
}

function isDir(s: StatResult | undefined): boolean | undefined {
  if (!s) return undefined;
  if (typeof s.isDirectory === "boolean") return s.isDirectory;
  const k = s.kind ?? s.type;
  return k === undefined ? undefined : k === "directory" || k === "dir";
}

export function foldersProvider(ctx: PluginContext, recents: Recents): PaletteProvider {
  return {
    async provide(query, signal) {
      const items: PaletteItem[] = [];
      const q = query.trim();
      if (q) {
        const typed = /^[a-z][a-z0-9+.-]*:/i.test(q) || q.startsWith("~") ? q : `/${q}`;
        const uri = parseLocationInput(typed, ctx.env.homeUri);
        if (uri) {
          const s = await stat(ctx, uri);
          if (signal.aborted) return [];
          const shown = displayUri(uri);
          if (s === null) {
            items.push({ id: `go:${uri}`, label: `No such folder: ${shown}`, icon: "warning", disabled: true, alwaysShow: true, run() {} });
          } else if (isDir(s) === false) {
            items.push({ id: `go:${uri}`, label: `Reveal ${shown}`, icon: "file", alwaysShow: true, run: () => ctx.workbench.reveal(uri) });
          } else {
            items.push({ id: `go:${uri}`, label: `Go to ${shown}`, icon: "folder", iconColor: "var(--color-folder)", alwaysShow: true, run: () => ctx.workbench.navigate(uri) });
          }
        }
      }
      recents.list().forEach((uri, i) => {
        items.push({
          id: `recent:${uri}`,
          label: displayUri(uri),
          description: "recent",
          icon: "clock",
          boost: 30 - i,
          run: () => ctx.workbench.navigate(uri),
        });
      });
      return items;
    },
  };
}

export function tabsProvider(ctx: PluginContext, recents: Recents): PaletteProvider {
  return {
    provide() {
      const items: PaletteItem[] = [];
      const state = ctx.workbench.getState();
      const open: string[] = [];
      for (const tab of state.tabs) {
        const active = tab.id === state.activeTabId;
        const base = { id: `tab:${tab.id}`, boost: active ? 0 : 100, run: () => ctx.workbench.activateTab(tab.id) };
        if (tab.kind === "location") {
          open.push(tab.uri);
          items.push({
            ...base,
            label: tab.title || basename(tab.uri) || displayUri(tab.uri),
            description: `${displayUri(tab.uri)}${active ? " · current" : ""}`,
            icon: "folder",
            iconColor: "var(--color-folder)",
          });
        } else {
          items.push({ ...base, label: tab.title, description: active ? "tab · current" : "tab", icon: tab.icon ?? "plugin" });
        }
      }
      // Kinds of plugin tab that can be opened (Settings, …).
      for (const c of ctx.registry.contributions<TabContribution[]>("atomo.workbench/tabs")) {
        for (const t of Array.isArray(c.value) ? c.value : []) {
          if (!ctx.context.evaluate(t.when) || state.tabs.some((x) => x.kind === "view" && x.view === t.id)) continue;
          items.push({ id: `open:${t.id}`, label: t.title, description: "open in a new tab", icon: t.icon ?? "plugin", run: () => void ctx.workbench.openTab({ view: t.id }) });
        }
      }
      recents.list().forEach((uri, i) => {
        if (open.some((o) => sameLocation(o, uri))) return;
        items.push({
          id: `recent:${uri}`,
          label: basename(uri) || displayUri(uri),
          description: displayUri(uri),
          icon: "clock",
          boost: 30 - i,
          run: () => ctx.workbench.navigate(uri),
        });
      });
      return items;
    },
  };
}
