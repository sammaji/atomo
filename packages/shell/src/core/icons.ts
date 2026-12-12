// `ctx.icons`: file icons from the active icon theme. `atomo.theming` compiles
// the theme into a lookup and provides it as `atomo.theming/icons@1`; until
// then (or without it) a built-in extension table answers. No plugin code
// runs per row.

import { mimeGroupOf, type Disposable, type FileIconSpec, type IconsApi } from "@atomo/sdk";
import { Emitter } from "./emitter";
import type { ServiceRegistry } from "./services";

export const ICONS_SERVICE = "atomo.theming/icons@1";

export interface IconResolver {
  forEntry(name: string, kind: "file" | "directory" | "symlink" | "special"): FileIconSpec;
  onDidChange(listener: () => void): Disposable;
}

export function defaultFileIcon(name: string, kind: "file" | "directory" | "symlink" | "special"): FileIconSpec {
  if (kind === "symlink") return { icon: "symlink", color: "--color-file" };
  const group = mimeGroupOf(name, kind);
  switch (group) {
    case "folder":
      return { icon: "folder", color: "--color-folder" };
    case "other":
      return { icon: "file", color: "--color-file" };
    default:
      return { icon: group, color: `--color-${group}` };
  }
}

export class IconService implements IconsApi {
  private resolver: IconResolver | undefined;
  private sub: Disposable | null = null;
  private v = 0;
  private changed = new Emitter<void>();

  constructor(services: ServiceRegistry) {
    const bind = () => {
      const next = services.getSync<IconResolver>(ICONS_SERVICE);
      if (next === this.resolver) return;
      this.sub?.dispose();
      this.resolver = next;
      this.sub = next ? next.onDidChange(() => this.bump()) : null;
      this.bump();
    };
    services.onDidChange((id) => id === ICONS_SERVICE && bind());
    bind();
  }

  private bump() {
    this.v++;
    this.changed.emit();
  }

  forEntry(name: string, kind: "file" | "directory" | "symlink" | "special"): FileIconSpec {
    return this.resolver?.forEntry(name, kind) ?? defaultFileIcon(name, kind);
  }

  version(): number {
    return this.v;
  }

  onDidChange(listener: () => void): Disposable {
    return this.changed.on(listener);
  }
}
