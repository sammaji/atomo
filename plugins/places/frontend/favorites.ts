// Favorites and locations: defaults from `os.platform` (well-known folder
// URIs and mounted volumes) when the OS plugin provides it, else derived from
// the home URI; user changes are persisted in plugin storage.

import { AtomoError, basename, childUri, displayUri, parseLocationInput, sameLocation, type PluginContext, type ProviderInfo } from "@atomo/sdk";
import { schemesListedByOwner } from "./extensions";

export interface Place {
  uri: string;
  label: string;
  icon?: string;
}

type Listener = () => void;

/** A path or URI from the OS plugin → a URI. */
export function toUri(value: unknown, homeUri: string): string | null {
  if (typeof value !== "string" || !value) return null;
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(value)) return value;
  return parseLocationInput(value, homeUri);
}

const WELL_KNOWN: Array<{ key: string; label: string; dir: string; icon: string; aliases?: string[] }> = [
  { key: "desktop", label: "Desktop", dir: "Desktop", icon: "desktop" },
  { key: "documents", label: "Documents", dir: "Documents", icon: "document" },
  { key: "downloads", label: "Downloads", dir: "Downloads", icon: "download" },
  { key: "pictures", label: "Pictures", dir: "Pictures", icon: "photo", aliases: ["photos"] },
  { key: "music", label: "Music", dir: "Music", icon: "music", aliases: ["audio"] },
  { key: "videos", label: "Videos", dir: "Videos", icon: "film", aliases: ["movies", "video"] },
];

/**
 * Default favorites from the OS's well-known folders (tolerant of shape), else
 * conventional folders under home. With `authoritative`, folders the OS did
 * not report (they don't exist) are left out instead of guessed.
 */
export function defaultFavorites(platform: string, homeUri: string, paths: unknown, authoritative = false): Place[] {
  const mac = platform.toLowerCase().startsWith("mac") || platform === "darwin";
  const rec: Record<string, unknown> = {};
  if (Array.isArray(paths)) {
    for (const p of paths) {
      const o = p as { id?: string; key?: string; name?: string; uri?: string; path?: string };
      const k = (o?.id ?? o?.key ?? o?.name ?? "").toLowerCase();
      if (k) rec[k] = o.uri ?? o.path;
    }
  } else if (paths && typeof paths === "object") {
    for (const [k, v] of Object.entries(paths as Record<string, unknown>)) {
      rec[k.toLowerCase()] = typeof v === "object" && v !== null ? ((v as { uri?: string }).uri ?? (v as { path?: string }).path) : v;
    }
  }
  const home = toUri(rec.home, homeUri) ?? homeUri;
  const out: Place[] = [{ uri: home, label: "Home", icon: "home" }];
  for (const w of WELL_KNOWN) {
    const fromOs = [w.key, ...(w.aliases ?? [])].map((k) => toUri(rec[k], homeUri)).find(Boolean);
    const uri = fromOs ?? (authoritative ? null : childUri(home, mac && w.key === "videos" ? "Movies" : w.dir, true));
    if (!uri) continue;
    out.push({ uri, label: mac && w.key === "videos" ? "Movies" : w.label, icon: w.icon });
  }
  return out;
}

export function defaultLocations(homeUri: string, volumes: unknown): Place[] {
  const list = Array.isArray(volumes) ? volumes : Array.isArray((volumes as { volumes?: unknown })?.volumes) ? (volumes as { volumes: unknown[] }).volumes : [];
  const out: Place[] = [];
  for (const v of list) {
    const o = v as { uri?: string; path?: string; mountPoint?: string; name?: string; label?: string };
    const uri = toUri(o?.uri ?? o?.mountPoint ?? o?.path, homeUri);
    if (!uri) continue;
    out.push({ uri, label: o.label ?? o.name ?? (basename(uri) || displayUri(uri)), icon: "drive" });
  }
  if (out.length === 0) out.push({ uri: "file:///", label: "Computer", icon: "drive" });
  return out;
}

/** Providers people browse as roots: not the local disk, not views over other providers. */
function isBrowsableRoot(p: Partial<ProviderInfo> & { authority?: unknown }): boolean {
  return typeof p.scheme === "string" && p.scheme !== "file" && p.virtual !== true && p.available !== false;
}

/**
 * A Location per browsable VFS provider (`gdrive`, `mem`, …), from the
 * contributions and, when known, what the VFS reports (availability, labels).
 * Its root is `<scheme>:///`, or `<scheme>://<authority>/` when it declares one.
 */
export function providerLocations(contributed: readonly unknown[], reported: unknown, hidden: ReadonlySet<string> = new Set()): Place[] {
  const merged = new Map<string, Partial<ProviderInfo> & { authority?: unknown }>();
  for (const c of contributed) {
    const p = c as Partial<ProviderInfo> | null;
    if (p && typeof p.scheme === "string") merged.set(p.scheme, { ...p });
  }
  const list = Array.isArray(reported) ? reported : Array.isArray((reported as { providers?: unknown })?.providers) ? (reported as { providers: unknown[] }).providers : [];
  for (const r of list) {
    const p = r as Partial<ProviderInfo> | null;
    if (p && typeof p.scheme === "string") merged.set(p.scheme, { ...merged.get(p.scheme), ...p });
  }
  const out: Place[] = [];
  for (const p of merged.values()) {
    if (!isBrowsableRoot(p) || hidden.has(p.scheme!)) continue;
    const authority = typeof p.authority === "string" ? p.authority : "";
    out.push({ uri: `${p.scheme}://${authority}/`, label: typeof p.label === "string" && p.label ? p.label : p.scheme!, icon: typeof p.icon === "string" ? p.icon : "cloud" });
  }
  return out.sort((a, b) => a.label.localeCompare(b.label));
}

async function optional<T>(ctx: PluginContext, method: string): Promise<T | undefined> {
  try {
    return await ctx.kernel.call<T>(method, {});
  } catch (e) {
    if (!(e instanceof AtomoError) || (e.code !== "not_found" && e.code !== "unavailable")) ctx.log.debug(`${method} failed`, e);
    return undefined;
  }
}

/** Observable favorites + locations, persisted per plugin. */
export class PlacesStore {
  private favorites: readonly Place[] = [];
  private locations: readonly Place[] = [];
  private volumes: readonly Place[] = [];
  private providers: readonly Place[] = [];
  private customized = false;
  private listeners = new Set<Listener>();

  constructor(private readonly ctx: PluginContext) {}

  async load(): Promise<void> {
    const { platform, homeUri } = this.ctx.env;
    const [stored, info] = await Promise.all([
      this.ctx.storage.get<unknown>("favorites").catch(() => undefined),
      optional<Record<string, unknown>>(this.ctx, "os.platform"),
    ]);
    // `os.platform` → { homeUri, desktopUri, documentsUri, …, volumes: [{ label, uri }] }.
    const paths = info ? Object.fromEntries(Object.entries(info).filter(([k]) => k.endsWith("Uri")).map(([k, v]) => [k.slice(0, -3), v])) : undefined;
    if (Array.isArray(stored)) {
      this.favorites = stored.filter((p): p is Place => typeof p?.uri === "string" && typeof p?.label === "string");
      this.customized = true;
    } else {
      this.favorites = defaultFavorites(info && typeof info.os === "string" ? info.os : platform, homeUri, paths, !!info);
    }
    this.volumes = defaultLocations(homeUri, info?.volumes);
    this.locations = [...this.volumes, ...this.providers];
    this.emit();
  }

  /**
   * Re-read the VFS providers; call again whenever the registry changes
   * (plugins come and go). Providers their plugin lists under Extensions are
   * left out here.
   */
  async refreshProviders(): Promise<void> {
    const contributed = this.ctx.registry.contributions<unknown[]>("atomo.vfs/providers").flatMap((c) => (Array.isArray(c.value) ? c.value : []));
    const reported = await optional<unknown>(this.ctx, "vfs.providers");
    const next = providerLocations(contributed, reported, schemesListedByOwner(this.ctx.registry.snapshot()));
    if (JSON.stringify(next) === JSON.stringify(this.providers)) return;
    this.providers = next;
    this.locations = [...this.volumes, ...this.providers];
    this.emit();
  }

  subscribe = (l: Listener): (() => void) => {
    this.listeners.add(l);
    return () => this.listeners.delete(l);
  };

  getFavorites = (): readonly Place[] => this.favorites;
  getLocations = (): readonly Place[] => this.locations;

  private emit() {
    for (const l of this.listeners) l();
  }

  private persist() {
    this.customized = true;
    void this.ctx.storage.set("favorites", this.favorites).catch((e) => this.ctx.log.warn("could not save favorites", e));
  }

  has(uri: string): boolean {
    return this.favorites.some((f) => sameLocation(f.uri, uri));
  }

  add(place: Place): boolean {
    if (this.has(place.uri)) return false;
    this.favorites = [...this.favorites, place];
    this.persist();
    this.emit();
    return true;
  }

  remove(uri: string): boolean {
    const next = this.favorites.filter((f) => !sameLocation(f.uri, uri));
    if (next.length === this.favorites.length) return false;
    this.favorites = next;
    this.persist();
    this.emit();
    return true;
  }

  async reset(): Promise<void> {
    await this.ctx.storage.set("favorites", undefined);
    this.customized = false;
    await this.load();
  }

  get isCustomized(): boolean {
    return this.customized;
  }
}
