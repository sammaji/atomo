// How a location is shown: its location view and sort. Settings the user
// saved for that location win, then the global defaults.

import type { ListingSpec, LocationViewContribution, PluginContext } from "@atomo/sdk";

export interface ViewSettings {
  viewMode: string;
  sort: ListingSpec["sort"];
  direction: ListingSpec["direction"];
}

interface StoredViewSettings {
  viewMode?: string;
  sort?: ListingSpec["sort"];
  direction?: ListingSpec["direction"];
}

export class ViewSettingsResolver {
  constructor(private readonly ctx: PluginContext) {}

  defaultSpec(): ListingSpec {
    return {
      sort: "name",
      direction: "asc",
      directoriesFirst: this.ctx.settings.get<boolean>("workbench.directoriesFirst") ?? true,
      showHidden: this.ctx.settings.get<boolean>("workbench.showHidden") ?? false,
      filter: "",
    };
  }

  locationViews(): LocationViewContribution[] {
    return this.ctx.registry
      .contributions<LocationViewContribution[]>("atomo.workbench/locationViews")
      .flatMap((c) => (Array.isArray(c.value) ? c.value : []))
      .sort((a, b) => (a.order ?? 1000) - (b.order ?? 1000));
  }

  /** A location view ID from an ID or a short mode (`list`, `grid`). */
  resolveViewMode(mode: string): string | undefined {
    const views = this.locationViews();
    return (views.find((v) => v.id === mode) ?? views.find((v) => v.mode === mode))?.id;
  }

  defaultViewMode(): string {
    return this.resolveViewMode(this.ctx.settings.get<string>("workbench.defaultViewMode") ?? "") ?? this.locationViews()[0]?.id ?? "atomo.view-list";
  }

  async forLocation(uri: string): Promise<ViewSettings> {
    let stored: StoredViewSettings | undefined;
    try {
      stored = await this.ctx.storage.get<StoredViewSettings>("view", { location: uri });
    } catch {
      stored = undefined;
    }
    return {
      viewMode: (stored?.viewMode && this.resolveViewMode(stored.viewMode)) || this.defaultViewMode(),
      sort: stored?.sort ?? "name",
      direction: stored?.direction ?? "asc",
    };
  }

  save(uri: string, settings: ViewSettings): void {
    void this.ctx.storage.set("view", settings, { location: uri }).catch(() => {});
  }
}
