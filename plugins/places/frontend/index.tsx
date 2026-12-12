// atomo.places: the Favorites, Locations and Extensions sections of the sidebar.

import { useSyncExternalStore } from "react";
import { basename, definePlugin, displayUri, sameLocation, useActiveTab, type PluginContext, type ViewProps } from "@atomo/sdk";
import { Disclosure, Icon, IconButton, cn } from "@atomo/ui";
import { ExpandedRows } from "./extensions";
import { extensionsSection } from "./ExtensionsSection";
import { PlacesStore, type Place } from "./favorites";

const ROW = "flex h-7 w-full min-w-0 items-center gap-2 rounded-md px-2 text-left text-sm text-sidebar-foreground outline-none focus-visible:ring-2 focus-visible:ring-sidebar-ring/50";

function PlaceRow({ ctx, place, active, onRemove }: { ctx: PluginContext; place: Place; active: boolean; onRemove?(): void }) {
  return (
    <li className={cn("group/place relative flex items-center rounded-md", active ? "bg-sidebar-accent" : "hover:bg-sidebar-accent/60")}>
      <button
        type="button"
        className={cn(ROW, active && "font-medium")}
        title={displayUri(place.uri)}
        aria-current={active ? "location" : undefined}
        onClick={() => void ctx.workbench.navigate(place.uri)}
      >
        <Icon name={place.icon ?? "folder"} size={16} className="text-sidebar-primary" />
        <span className="truncate">{place.label}</span>
      </button>
      {onRemove && (
        <span className="absolute right-1 opacity-0 group-focus-within/place:opacity-100 group-hover/place:opacity-100">
          <IconButton icon="close" size="s" label={`Remove ${place.label} from Favorites`} tooltip={false} onPress={onRemove} />
        </span>
      )}
    </li>
  );
}

function Section({ ctx, title, places, onRemove }: { ctx: PluginContext; title: string; places: readonly Place[]; onRemove?(p: Place): void }) {
  const tab = useActiveTab();
  const location = tab?.kind === "location" ? tab.uri : null;
  return (
    <Disclosure title={title} variant="section" defaultExpanded>
      <ul className="m-0 flex list-none flex-col gap-px px-2 pb-2" role="list">
        {places.map((p) => (
          <PlaceRow key={p.uri} ctx={ctx} place={p} active={!!location && sameLocation(p.uri, location)} onRemove={onRemove ? () => onRemove(p) : undefined} />
        ))}
      </ul>
    </Disclosure>
  );
}

export default definePlugin({
  async activate(ctx) {
    const store = new PlacesStore(ctx);
    const expanded = new ExpandedRows(ctx);
    await Promise.all([store.load(), expanded.load()]);
    await store.refreshProviders();
    ctx.registry.onDidChange(() => void store.refreshProviders());

    const Favorites = (_: ViewProps) => {
      const places = useSyncExternalStore(store.subscribe, store.getFavorites);
      return <Section ctx={ctx} title="Favorites" places={places} onRemove={(p) => store.remove(p.uri)} />;
    };
    const Locations = () => {
      const places = useSyncExternalStore(store.subscribe, store.getLocations);
      return <Section ctx={ctx} title="Locations" places={places} />;
    };
    ctx.views.register("atomo.places.favorites", Favorites);
    ctx.views.register("atomo.places.locations", Locations);
    ctx.views.register("atomo.places.extensions", extensionsSection(ctx, expanded));

    ctx.commands.register<{ uri?: unknown } | undefined>("atomo.places.addToFavorites", async (args, inv) => {
      let uri = typeof args?.uri === "string" ? args.uri : undefined;
      if (!uri) {
        const pane = ctx.workbench.activePane();
        const rows = pane?.selectedRows(2) ?? [];
        if (rows.length === 1 && rows[0]!.kind === "directory") {
          uri = inv.resources[0] ?? (await ctx.workbench.resolveSelection())[0];
        }
        uri ??= pane?.tab().uri;
      }
      if (!uri) return;
      const label = basename(uri) || displayUri(uri);
      if (store.add({ uri, label, icon: "folder" })) ctx.ui.notify({ kind: "success", message: `Added “${label}” to Favorites` });
      else ctx.ui.notify(`“${label}” is already in Favorites`);
    });
    ctx.commands.register(
      "atomo.places.removeFromFavorites",
      (args: { uri?: unknown } | undefined) => {
        if (typeof args?.uri !== "string" || !store.remove(args.uri)) ctx.ui.notify({ kind: "warning", message: "That location is not in Favorites" });
      },
      { resources: "none" },
    );
    ctx.commands.register(
      "atomo.places.resetFavorites",
      async () => {
        if (await ctx.ui.confirm({ title: "Reset Favorites?", message: "Your pinned folders are replaced by the default ones.", confirmLabel: "Reset", destructive: true })) await store.reset();
      },
      { resources: "none" },
    );
  },
});
