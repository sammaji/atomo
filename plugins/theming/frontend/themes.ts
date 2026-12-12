// Pure theme logic: which tokens apply, and the compiled icon lookup.

import { extension, type ColorThemeContribution, type FileIconSpec, type IconThemeContribution } from "@atomo/sdk";

export interface AppliedTheme {
  id: string;
  /** The class put on the root element; `auto` themes resolve it from the OS preference. */
  scheme: "light" | "dark";
  tokens: Record<string, string>;
}

/** Resolve the configured theme; `auto` follows `prefersDark`. Unknown IDs fall back to auto, then the first theme. */
export function resolveTheme(themes: readonly ColorThemeContribution[], id: string | undefined, prefersDark: boolean): AppliedTheme | null {
  const theme = themes.find((t) => t.id === id) ?? themes.find((t) => t.kind === "auto") ?? themes[0];
  if (!theme) return null;
  if (theme.kind === "auto") {
    const target = themes.find((t) => t.id === (prefersDark ? theme.dark : theme.light) && t.kind !== "auto");
    return { id: theme.id, scheme: prefersDark ? "dark" : "light", tokens: { ...(target?.tokens ?? {}) } };
  }
  return { id: theme.id, scheme: theme.kind === "light" ? "light" : "dark", tokens: { ...(theme.tokens ?? {}) } };
}

/** Only design tokens may be set: `--name: value` without anything that could escape the declaration. */
export function safeTokens(tokens: Record<string, string>): Array<[string, string]> {
  return Object.entries(tokens).filter(([k, v]) => /^--[a-z0-9-]+$/.test(k) && typeof v === "string" && !/[;{}<>]|url\(|expression\(/i.test(v));
}

export type IconLookup = (name: string, kind: "file" | "directory" | "symlink" | "special") => FileIconSpec;

/** Compile an icon theme into maps, so drawing a row runs no plugin code. */
export function compileIconTheme(theme: IconThemeContribution | undefined): IconLookup | null {
  if (!theme) return null;
  const ext = new Map(Object.entries(theme.extensions ?? {}).map(([k, v]) => [k.toLowerCase(), v]));
  const files = new Map(Object.entries(theme.filenames ?? {}));
  const folders = new Map(Object.entries(theme.folderNames ?? {}));
  const colors = theme.colors ?? {};
  const spec = (icon: string): FileIconSpec => ({ icon, color: colors[icon] });
  const cache = new Map<string, FileIconSpec>();
  const cached = (icon: string) => {
    let s = cache.get(icon);
    if (!s) cache.set(icon, (s = spec(icon)));
    return s;
  };
  return (name, kind) => {
    if (kind === "directory") return cached(folders.get(name) ?? theme.folder ?? "folder");
    if (kind === "symlink") return cached(theme.symlink ?? "symlink");
    return cached(files.get(name) ?? ext.get(extension(name)) ?? theme.file ?? "file");
  };
}
