// The window, tab, navigation, selection and view commands of `atomo.workbench`.

import {
  AtomoError,
  basename,
  displayUri,
  parentUri,
  parseLocationInput,
  type CommandHandler,
  type CommandRegistrationOptions,
  type ListingSpec,
  type PluginContext,
} from "@atomo/sdk";
import type { WorkbenchModel } from "./model";
import { openWithOs, resolveContainers } from "./open";
import type { Pane } from "./pane";

const SORT_KEYS = new Set<string>(["name", "size", "modified", "kind"]);

function record(args: unknown): Record<string, unknown> {
  return args && typeof args === "object" && !Array.isArray(args) ? (args as Record<string, unknown>) : {};
}

function requireString(args: unknown, key: string): string {
  const v = record(args)[key];
  if (typeof v !== "string" || v.length === 0) throw new AtomoError("invalid_params", `\`${key}\` must be a non-empty string`);
  return v;
}

export function registerCommands(ctx: PluginContext, m: WorkbenchModel): void {
  const pane = (): Pane => {
    if (!m.activeLocationTab()) throw new AtomoError("unavailable", "no folder is open in the tab in front");
    return m.pane;
  };
  const nav: CommandRegistrationOptions = { resources: "none" };
  const reg = (id: string, handler: CommandHandler, options: CommandRegistrationOptions = nav) => ctx.commands.register(`atomo.workbench.${id}`, handler, options);

  // Navigation
  reg("goBack", () => pane().back());
  reg("goForward", () => pane().forward());
  reg("goUp", () => {
    const here = pane().tab().uri;
    const up = parentUri(here);
    if (up) return pane().go(up, { select: basename(here) || undefined });
  });
  reg("goHome", () => m.navigate(ctx.env.homeUri));
  reg("goTo", (args) => {
    const uri = parseLocationInput(requireString(args, "location"), ctx.env.homeUri);
    if (!uri) throw new AtomoError("invalid_params", "empty location");
    return m.navigate(uri);
  });
  reg("navigate", (args) => m.navigate(requireString(args, "uri"), { newTab: record(args).newTab === true }));

  // Opening
  reg(
    "open",
    async (_args, inv) => {
      const p = pane();
      const rows = p.selectedRows();
      const uriOf = (r: (typeof rows)[number]) => p.rowUri(r);
      const folders = rows.filter((r) => r.kind === "directory").map(uriOf).filter((u): u is string => !!u);
      const files = rows.filter((r) => r.kind !== "directory").map(uriOf).filter((u): u is string => !!u);
      // Archives and other containers open as folders; the rest goes to the OS.
      const { containers, external } = files.length ? await resolveContainers(ctx, files) : { containers: [], external: [] };
      const places = [...folders, ...containers];
      for (const u of places.slice(1)) m.openTab({ uri: u, background: true });
      if (external.length) await openWithOs(ctx, external, inv.source === "plugin" ? undefined : inv.source);
      if (places[0]) await p.go(places[0]);
    },
    nav,
  );
  reg("openExternally", async (_args, inv) => {
    const p = pane();
    const uris = p
      .selectedRows()
      .filter((r) => r.kind !== "directory")
      .map((r) => p.rowUri(r))
      .filter((u): u is string => !!u);
    if (uris.length) await openWithOs(ctx, uris, inv.source === "plugin" ? undefined : inv.source);
  });
  reg("openInNewTab", () => {
    const p = pane();
    for (const r of p.selectedRows(16)) {
      const u = r.kind === "directory" ? p.rowUri(r) : null;
      if (u) m.openTab({ uri: u });
    }
  });
  reg(
    "copyPath",
    async (_args, inv) => {
      const uris = inv.resources.length ? inv.resources : [pane().tab().uri];
      const text = uris.map((u) => (u.startsWith("file:") ? displayUri(u) : u)).join("\n");
      await navigator.clipboard.writeText(text);
      ctx.ui.notify({ kind: "success", message: uris.length === 1 ? "Path copied" : `${uris.length} paths copied`, timeoutMs: 2000 });
    },
    { resources: "selection" },
  );

  // Tabs
  reg("newTab", () => void m.openTab());
  reg("openTab", (args) => {
    const a = record(args);
    if (typeof a.view === "string") return m.openTab({ view: a.view, state: a.state, title: typeof a.title === "string" ? a.title : undefined });
    return m.openTab({ uri: typeof a.uri === "string" ? a.uri : undefined });
  });
  reg("closeTab", () => m.closeTab(m.getState().activeTabId));
  reg("closeOtherTabs", () => m.closeOtherTabs(m.getState().activeTabId));
  reg("reopenClosedTab", () => m.reopenClosedTab());
  reg("nextTab", () => m.cycleTab(1));
  reg("previousTab", () => m.cycleTab(-1));

  // View
  reg("toggleHidden", () => ctx.settings.set("workbench.showHidden", !(ctx.settings.get<boolean>("workbench.showHidden") ?? false)));
  reg("toggleDirectoriesFirst", () => ctx.settings.set("workbench.directoriesFirst", !(ctx.settings.get<boolean>("workbench.directoriesFirst") ?? true)));
  reg("refresh", () => pane().load(true, false));
  const setMode = (mode: string) => {
    const id = m.views.resolveViewMode(mode);
    if (!id) throw new AtomoError("invalid_params", `no location view "${mode}"`);
    pane().setViewMode(id);
  };
  reg("setViewMode", (args) => setMode(requireString(args, "mode")));
  reg("viewAsList", () => setMode("list"));
  reg("viewAsGrid", () => setMode("grid"));
  reg("sortBy", (args) => {
    const key = requireString(args, "key");
    if (!SORT_KEYS.has(key)) throw new AtomoError("invalid_params", `unknown sort key "${key}"`);
    const sort = key as ListingSpec["sort"];
    const requested = record(args).direction;
    const p = pane();
    const spec = p.tab().spec;
    const direction: ListingSpec["direction"] =
      requested === "asc" || requested === "desc"
        ? requested
        : spec.sort === sort
          ? spec.direction === "asc"
            ? "desc"
            : "asc"
          : sort === "name" || sort === "kind"
            ? "asc"
            : "desc";
    p.setSpec({ sort, direction });
  });
  reg("toggleSortDirection", () => {
    const p = pane();
    p.setSpec({ direction: p.tab().spec.direction === "asc" ? "desc" : "asc" });
  });

  // Selection
  reg("selectAll", () => pane().select({ type: "all" }));
  reg("selectNone", () => pane().select({ type: "none" }));
  reg("invertSelection", () => pane().select({ type: "invert" }));

  // Window parts and focus
  reg("toggleSidebar", () => m.setParts({ sidebar: !m.getState().parts.sidebar }));
  reg("toggleInspector", () => m.setParts({ inspector: !m.getState().parts.inspector }));
  reg("togglePanel", () => m.setParts({ panel: !m.getState().parts.panel }));
  reg("focusLocation", () => m.requestLocationFocus());
  reg("focusList", () => pane().focus());
  reg("showPalette", (_args, inv) => ctx.commands.execute("atomo.palette.show", { prefix: ">" }, { source: inv.source === "plugin" ? undefined : inv.source }));
}
