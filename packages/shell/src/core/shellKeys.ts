// Context keys the shell owns: window, focus, tabs, the location in front
// and its selection. Derived from the workbench model and the DOM; pushed
// into the context store only when they change, so dependent when-clauses
// re-evaluate precisely.
//
//   window.focused · focus.part · tabs.count · tab.kind · tab.view ·
//   pane.location · pane.location.scheme · pane.location.isVirtual ·
//   pane.location.isRoot · pane.location.caps.<cap> · pane.viewMode ·
//   pane.canGoBack · pane.canGoForward · selection.count · selection.kinds ·
//   selection.schemes · selection.commonMimeGroup · selection.extensions ·
//   selection.allFiles · selection.allFolders · listing.loading · listing.total

import {
  extension,
  mimeGroupOf,
  parentUri,
  scheme as schemeOf,
  selectionCount,
  type ListingHandle,
  type LocationViewContribution,
  type Row,
} from "@atomo/sdk";
import type { ContextKeyService } from "./context";
import { isNotFound, type KernelPort } from "./kernelPort";
import type { RegistryStore } from "./registry";
import type { WorkbenchProxy } from "./workbenchProxy";

const STANDARD_CAPS = [
  "write",
  "rename",
  "server-side-copy",
  "watch",
  "random-access",
  "trash",
  "symlinks",
  "posix-permissions",
  "xattrs",
  "case-insensitive",
  "versions",
  "native-search",
  "native-thumbnails",
];

interface ProviderInfo {
  scheme: string;
  virtual?: boolean;
  capabilities?: string[];
}

export class ShellKeys {
  private listing: ListingHandle | null = null;
  private unsubListing: (() => void) | null = null;
  private detectTimer: ReturnType<typeof setTimeout> | null = null;
  private detectSeq = 0;
  private typesAvailable = true;
  private providers = new Map<string, ProviderInfo>();

  constructor(
    private readonly ctx: ContextKeyService,
    private readonly workbench: WorkbenchProxy,
    private readonly registry: RegistryStore,
    private readonly kernel: KernelPort,
  ) {}

  start(): void {
    this.loadProviders();
    this.registry.onDidChange(() => {
      this.loadProviders();
      this.update();
    });
    this.workbench.onDidChange(() => this.update());
    if (typeof window !== "undefined") {
      const focus = () => this.ctx.set("window.focused", document.hasFocus());
      window.addEventListener("focus", focus);
      window.addEventListener("blur", focus);
      focus();
      document.addEventListener("focusin", (e) => this.ctx.set("focus.part", focusPart(e.target)), true);
      document.addEventListener("focusout", () => {
        // Focus moving to nothing (e.g. clicking empty chrome): settle on the next tick.
        setTimeout(() => this.ctx.set("focus.part", focusPart(document.activeElement)), 0);
      }, true);
    }
    this.update();
  }

  private loadProviders() {
    this.providers.clear();
    for (const { value } of this.registry.items<ProviderInfo>("atomo.vfs/providers")) {
      if (value?.scheme) this.providers.set(value.scheme, value);
    }
    // The VFS may know more (mounts, narrowed caps); optional.
    void this.kernel
      .call<unknown>("vfs.providers", {})
      .then((r) => {
        const list = Array.isArray(r) ? r : Array.isArray((r as { providers?: unknown })?.providers) ? (r as { providers: unknown[] }).providers : [];
        let changed = false;
        for (const p of list as ProviderInfo[]) {
          if (p && typeof p.scheme === "string") {
            this.providers.set(p.scheme, { ...this.providers.get(p.scheme), ...p });
            changed = true;
          }
        }
        if (changed) this.update();
      })
      .catch(() => {});
  }

  private update(): void {
    const s = this.workbench.getState();
    const active = s.tabs.find((t) => t.id === s.activeTabId);
    const tab = active?.kind === "location" ? active : undefined;
    const pane = tab ? this.workbench.activePane() : null;
    const keys: Record<string, unknown> = {
      "tabs.count": s.tabs.length,
      "tab.kind": active?.kind,
      "tab.view": active?.kind === "view" ? active.view : undefined,
      "workbench.sidebarVisible": s.parts.sidebar,
      "workbench.inspectorVisible": s.parts.inspector,
      "workbench.panelVisible": s.parts.panel,
    };
    const scheme = tab ? schemeOf(tab.uri) : undefined;
    const provider = scheme === undefined ? undefined : this.providers.get(scheme);
    keys["pane.location"] = tab?.uri ?? "";
    keys["pane.location.scheme"] = scheme;
    keys["pane.location.isVirtual"] = provider?.virtual ?? false;
    keys["pane.location.isRoot"] = tab ? parentUri(tab.uri) === null : true;
    keys["pane.canGoBack"] = !!tab && tab.back.length > 0;
    keys["pane.canGoForward"] = !!tab && tab.forward.length > 0;
    const caps = new Set(provider?.capabilities ?? []);
    for (const cap of new Set([...STANDARD_CAPS, ...caps])) keys[`pane.location.caps.${cap}`] = caps.has(cap);
    const view = tab ? this.registry.items<LocationViewContribution>("atomo.workbench/locationViews").find((v) => v.value.id === tab.viewMode)?.value : undefined;
    keys["pane.viewMode"] = tab ? (view?.mode ?? tab.viewMode) : undefined;
    const listing = pane?.listing ?? null;
    if (listing !== this.listing) {
      this.unsubListing?.();
      this.listing = listing;
      this.unsubListing = listing ? listing.subscribe(() => this.updateListing()) : null;
    }
    const total = listing?.getState().total ?? 0;
    const count = tab ? selectionCount(tab.selection, total) : 0;
    const rows = pane && count > 0 ? pane.selectedRows(500) : [];
    const kinds = [...new Set(rows.map((r) => r.kind))].sort();
    keys["selection.count"] = count;
    keys["selection.kinds"] = kinds;
    keys["selection.schemes"] = count > 0 && scheme !== undefined ? [scheme] : [];
    keys["selection.allFiles"] = count > 0 && rows.length > 0 && rows.every((r) => r.kind === "file");
    keys["selection.allFolders"] = count > 0 && rows.length > 0 && rows.every((r) => r.kind === "directory");
    keys["selection.commonMimeGroup"] = commonGroup(rows.map((r) => topLevelGuess(r)));
    keys["selection.extensions"] = [...new Set(rows.filter((r) => r.kind !== "directory").map((r) => extension(r.name)))].filter(Boolean).sort();
    this.ctx.patch(keys);
    this.updateListing();
    this.scheduleDetect(rows);
  }

  private updateListing() {
    const st = this.listing?.getState();
    this.ctx.patch({ "listing.loading": st?.status === "loading", "listing.total": st?.total ?? 0 });
  }

  /** Refine `selection.commonMimeGroup` with `types.detect` (batched, debounced). */
  private scheduleDetect(rows: Row[]) {
    if (this.detectTimer) clearTimeout(this.detectTimer);
    const items = rows.slice(0, 500).map((r) => ({ name: r.name, isDir: r.kind === "directory" }));
    if (!this.typesAvailable || items.length === 0) return;
    const seq = ++this.detectSeq;
    this.detectTimer = setTimeout(() => {
      this.kernel
        .call<Array<{ group?: string; mime?: string }>>("types.detect", { items })
        .then((r) => {
          if (seq !== this.detectSeq || !Array.isArray(r) || r.length !== items.length) return;
          // `group` is the MIME top-level type (`image`, `text`, `inode`…).
          this.ctx.set("selection.commonMimeGroup", commonGroup(r.map((t) => t?.group ?? t?.mime?.split("/")[0] ?? "application")));
        })
        .catch((e) => {
          if (isNotFound(e)) this.typesAvailable = false; // not built: keep the extension-based answer
        });
    }, 120);
  }
}

/** The MIME top-level type guessed from the name, until `types.detect` answers. */
function topLevelGuess(r: Row): string {
  const g = mimeGroupOf(r.name, r.kind);
  switch (g) {
    case "folder":
      return "inode";
    case "image":
    case "video":
    case "audio":
    case "font":
    case "text":
      return g;
    case "code":
      return "text";
    default:
      return "application";
  }
}

function commonGroup(groups: string[]): string | undefined {
  if (groups.length === 0) return undefined;
  const first = groups[0]!;
  return groups.every((g) => g === first) ? first : "mixed";
}

/** `focus.part`: nearest `data-focus-part`, or `input` for editable elements. */
export function focusPart(target: EventTarget | null): string {
  const el = target as HTMLElement | null;
  if (!el || typeof el.closest !== "function") return "none";
  const tag = el.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || el.isContentEditable) {
    const part = el.closest("[data-focus-part]")?.getAttribute("data-focus-part");
    return part === "palette" ? "palette" : "input";
  }
  return el.closest("[data-focus-part]")?.getAttribute("data-focus-part") ?? "none";
}
