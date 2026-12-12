// atomo.theming: applies the active color theme before first paint
// (activated `onStartup`), follows `prefers-color-scheme` for Auto, and
// provides the compiled file icon theme as `atomo.theming/icons@1`.

import { definePlugin, type ColorThemeContribution, type Disposable, type IconThemeContribution, type PluginContext } from "@atomo/sdk";
import { compileIconTheme, resolveTheme, safeTokens, type IconLookup } from "./themes";

function themes<T>(ctx: PluginContext, point: string): T[] {
  return ctx.registry.contributions<T[]>(point).flatMap((c) => (Array.isArray(c.value) ? c.value : []));
}

let applied: string[] = [];

function applyColorTheme(ctx: PluginContext) {
  const prefersDark = typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: dark)").matches;
  const theme = resolveTheme(themes<ColorThemeContribution>(ctx, "atomo.theming/colorThemes"), ctx.settings.get<string>("theming.colorTheme"), prefersDark);
  const root = document.documentElement;
  for (const k of applied) root.style.removeProperty(k);
  applied = [];
  const scheme = theme?.scheme ?? (prefersDark ? "dark" : "light");
  root.classList.toggle("dark", scheme === "dark");
  root.classList.toggle("light", scheme === "light");
  if (!theme) return;
  for (const [k, v] of safeTokens(theme.tokens)) {
    root.style.setProperty(k, v);
    applied.push(k);
  }
  root.setAttribute("data-theme", theme.id);
}

class IconService {
  private lookup: IconLookup | null = null;
  private listeners = new Set<() => void>();
  constructor(private readonly ctx: PluginContext) {
    this.refresh();
  }
  refresh() {
    const list = themes<IconThemeContribution>(this.ctx, "atomo.theming/iconThemes");
    const id = this.ctx.settings.get<string>("theming.iconTheme");
    this.lookup = compileIconTheme(list.find((t) => t.id === id) ?? list[0]);
    for (const l of this.listeners) l();
  }
  forEntry(name: string, kind: "file" | "directory" | "symlink" | "special") {
    return this.lookup?.(name, kind) ?? { icon: kind === "directory" ? "folder" : "file", color: kind === "directory" ? "--color-folder" : "--color-file" };
  }
  onDidChange(listener: () => void): Disposable {
    this.listeners.add(listener);
    return { dispose: () => void this.listeners.delete(listener) };
  }
}

export default definePlugin({
  activate(ctx) {
    applyColorTheme(ctx);
    ctx.track(ctx.settings.onDidChange(["theming.colorTheme"], () => applyColorTheme(ctx)));
    ctx.track(ctx.registry.onDidChange(() => applyColorTheme(ctx)));
    const mq = matchMedia("(prefers-color-scheme: dark)");
    const onScheme = () => applyColorTheme(ctx);
    mq.addEventListener("change", onScheme);
    ctx.track({ dispose: () => mq.removeEventListener("change", onScheme) });

    const icons = new IconService(ctx);
    ctx.services.provide("atomo.theming/icons@1", icons);
    ctx.track(ctx.settings.onDidChange(["theming.iconTheme"], () => icons.refresh()));
    ctx.track(ctx.registry.onDidChange(() => icons.refresh()));

    const pick = async (point: string, setting: string, title: string) => {
      const list = themes<{ id: string; label: string }>(ctx, point);
      const current = ctx.settings.get<string>(setting);
      const choice = await ctx.ui.quickPick(
        list.map((t) => ({ id: t.id, label: t.label, description: t.id === current ? "current" : undefined })),
        { title, placeholder: title },
      );
      if (choice) await ctx.settings.set(setting, choice.id);
    };
    ctx.commands.register("atomo.theming.selectColorTheme", () => pick("atomo.theming/colorThemes", "theming.colorTheme", "Color Theme"), { resources: "none" });
    ctx.commands.register("atomo.theming.selectIconTheme", () => pick("atomo.theming/iconThemes", "theming.iconTheme", "File Icon Theme"), { resources: "none" });
  },
  deactivate() {
    const root = document.documentElement;
    for (const k of applied) root.style.removeProperty(k);
    applied = [];
    root.removeAttribute("data-theme");
  },
});
