// Discovery of in-realm frontend halves: every
// `plugins/<dir>/frontend/index.ts(x)` is bundled with the shell, code-split
// per plugin, and matched to its registry entry by the manifest next to it.
// Nothing here is imported until the plugin activates.

import type { ModuleLoader } from "./pluginHost";

const modules = import.meta.glob<false, string, ModuleLoaderResult>("../../../../plugins/*/frontend/index.{ts,tsx}");
interface ManifestHead {
  id?: string;
  activationEvents?: string[];
  contributes?: Record<string, unknown>;
}

const manifests = import.meta.glob<ManifestHead>("../../../../plugins/*/atomo-plugin.json", { eager: true, import: "default" });

type ModuleLoaderResult = Awaited<ReturnType<ModuleLoader>>;

function pluginDir(path: string): string {
  return /plugins\/([^/]+)\//.exec(path)?.[1] ?? path;
}

/** Plugin ID → lazy loader of its frontend module. */
export function discoverFrontendModules(): Map<string, ModuleLoader> {
  const idByDir = new Map<string, string>();
  for (const [path, manifest] of Object.entries(manifests)) {
    if (manifest?.id) idByDir.set(pluginDir(path), manifest.id);
  }
  const out = new Map<string, ModuleLoader>();
  for (const [path, load] of Object.entries(modules)) {
    const id = idByDir.get(pluginDir(path));
    if (id) out.set(id, load as ModuleLoader);
    else console.warn(`[atomo] ${path} has no atomo-plugin.json next to it; ignored`);
  }
  return out;
}

/**
 * Start fetching the chunks the first paint needs (`onStartup` halves, layouts
 * and location views) while the handshake and bootstrap are in flight. This
 * only warms the module cache: nothing activates before its event, and the
 * kernel's registry still decides what is usable.
 */
export function prefetchFirstPaint(loaders: ReadonlyMap<string, ModuleLoader>): void {
  for (const manifest of Object.values(manifests)) {
    const critical =
      manifest?.activationEvents?.includes("onStartup") ||
      manifest?.contributes?.["atomo.workbench/layouts"] !== undefined ||
      manifest?.contributes?.["atomo.workbench/locationViews"] !== undefined;
    const load = manifest?.id ? loaders.get(manifest.id) : undefined;
    if (critical && load) void load().catch(() => {});
  }
}
