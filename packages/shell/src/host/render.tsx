// Rendering contributions: slots, tabs, location views and the root layout.
// Every contribution renders inside an attributed error boundary; rendering
// one activates its plugin first (`onView:<id>`, `onLocationView:<id>`).
// Declarative items (toolbar buttons, status text, sidebar links) are drawn by
// the host with no plugin code at all.

import { Component, Suspense, useCallback, useMemo, useRef, useSyncExternalStore, type ComponentType, type ReactNode } from "react";
import {
  PluginContextProvider,
  basename,
  sameLocation,
  shallowEqual,
  useStoreSelector,
  type LocationViewContribution,
  type SidebarItem,
  type SlotItem,
  type SlotProps,
  type TabContribution,
  type TabResource,
  type TabState,
  type ViewProps,
  type WorkbenchState,
} from "@atomo/sdk";
import { Button, Disclosure, EmptyState, Icon, IconButton, cn } from "@atomo/ui";
import type { ComponentRegistry } from "../core/views";
import type { Shell } from "../shell";

// ---------------------------------------------------------------------------
// Activation on render
//
// Not a Suspense resource: React throttles revealing suspended content
// (~300 ms), which would delay the first folder on screen. Instead the item
// renders nothing until its plugin is active, then re-renders.

const failures = new WeakMap<Shell, Map<string, Error>>();

function failuresOf(shell: Shell): Map<string, Error> {
  let map = failures.get(shell);
  if (!map) failures.set(shell, (map = new Map()));
  return map;
}

const asError = (e: unknown) => (e instanceof Error ? e : new Error(String(e)));

/** Forget a remembered activation failure, so rendering activates the plugin again. */
export function forgetActivation(shell: Shell, plugin: string) {
  failures.get(shell)?.delete(plugin);
}

/** True once `plugin` is active; starts activating it; throws its activation error. */
function usePluginActive(shell: Shell, plugin: string, reason: string): boolean {
  const subscribe = useCallback(
    (cb: () => void) => {
      const d = shell.host.onDidChange((id) => id === plugin && cb());
      return () => d.dispose();
    },
    [shell, plugin],
  );
  const state = useSyncExternalStore(subscribe, () => shell.host.state(plugin).state);
  const fails = failuresOf(shell);
  const failed = fails.get(plugin);
  if (failed) throw failed;
  // Failed outside this render (a sandbox killed by its watchdog): show the
  // error card; Retry re-activates. Never restart a crashed half on its own.
  if (state === "failed") throw new Error(shell.host.state(plugin).error ?? `${plugin} failed`);
  if (state === "inactive") {
    // Kick off activation outside render; the subscription re-renders us.
    queueMicrotask(() => {
      if (shell.host.state(plugin).state === "active" || fails.has(plugin)) return;
      shell.host.activate(plugin, reason).catch((e: unknown) => fails.set(plugin, asError(e)));
    });
  }
  return state === "active";
}

// ---------------------------------------------------------------------------
// Error boundary with attribution

interface BoundaryProps {
  shell: Shell;
  plugin: string;
  label: string;
  compact?: boolean;
  children: ReactNode;
}

export class ContributionBoundary extends Component<BoundaryProps, { error: Error | null }> {
  override state: { error: Error | null } = { error: null };

  static getDerivedStateFromError(error: Error) {
    return { error };
  }

  override componentDidCatch(error: Error) {
    console.error(`[atomo] ${this.props.plugin} / ${this.props.label} failed to render`, error);
  }

  private retry = () => {
    const { shell, plugin } = this.props;
    forgetActivation(shell, plugin);
    if (shell.host.state(plugin).state === "failed") {
      void shell.host.activate(plugin, "retry").catch((e: unknown) => failuresOf(shell).set(plugin, asError(e)));
    }
    this.setState({ error: null });
  };

  override render() {
    const { error } = this.state;
    if (!error) return this.props.children;
    const { shell, plugin, compact } = this.props;
    const name = shell.registry.displayName(plugin);
    const disable = () => void shell.kernel.call("plugins.setEnabled", { id: plugin, enabled: false }).catch((e) => shell.notifyError(`Could not disable ${name}`, e));
    if (compact) {
      return (
        <button type="button" role="status" title={`${name} failed: ${error.message}. Click to retry.`} className="inline-flex items-center gap-1 rounded-sm px-1 text-warning hover:bg-accent" onClick={this.retry}>
          <Icon name="warning" size={13} />
        </button>
      );
    }
    return (
      <div role="status" className="m-2 flex flex-wrap items-center gap-2 rounded-lg border border-warning/30 bg-warning/8 px-3 py-2 text-xs" title={error.message}>
        <Icon name="warning" size={14} className="text-warning" />
        <span className="min-w-0 flex-1">
          <strong>{name}</strong> failed to show this
        </span>
        <Button size="s" variant="ghost" onPress={this.retry}>
          Retry
        </Button>
        <Button size="s" variant="ghost" onPress={disable}>
          Disable
        </Button>
        <span className="basis-full truncate font-mono text-2xs text-muted-foreground">{error.message}</span>
      </div>
    );
  }
}

// ---------------------------------------------------------------------------
// Hooks over shell stores

function useRegistered<P>(registry: ComponentRegistry<P>, id: string): ComponentType<P> | undefined {
  const subscribe = useCallback(
    (cb: () => void) => {
      const d = registry.onDidChange((changed) => changed === id && cb());
      return () => d.dispose();
    },
    [registry, id],
  );
  return useSyncExternalStore(subscribe, () => registry.get(id));
}

/** Items whose when-clause holds, re-evaluated only when one of their keys changes. */
function useVisibleItems(shell: Shell, items: readonly SlotItem[]): SlotItem[] {
  const compiled = useMemo(() => items.map((i) => shell.context.compile(i.when)), [shell, items]);
  const keys = useMemo(() => [...new Set(compiled.flatMap((c) => c.keys))], [compiled]);
  const subscribe = useCallback(
    (cb: () => void) => {
      if (keys.length === 0) return () => {};
      const d = shell.context.onDidChange(keys, cb);
      return () => d.dispose();
    },
    [shell, keys],
  );
  const mask = useSyncExternalStore(subscribe, () => shell.context.evaluateMany(compiled).map((b) => (b ? "1" : "0")).join(""));
  return useMemo(() => items.filter((_, i) => mask[i] === "1"), [items, mask]);
}

function useSlot(shell: Shell, name: string): readonly SlotItem[] {
  const subscribe = useCallback(
    (cb: () => void) => {
      const d = shell.slots.onDidChange(cb);
      return () => d.dispose();
    },
    [shell],
  );
  return useSyncExternalStore(subscribe, () => shell.slots.items(name));
}

/** A slice of the workbench state; re-renders only when the slice changes (shallowly). */
function useWorkbenchSlice<T>(shell: Shell, select: (s: WorkbenchState) => T): T {
  const subscribe = useCallback(
    (cb: () => void) => {
      const d = shell.workbench.onDidChange(cb);
      return () => d.dispose();
    },
    [shell],
  );
  return useStoreSelector(subscribe, () => shell.workbench.getState(), select, shallowEqual);
}

const activeLocation = (s: WorkbenchState): string | null => {
  const t = s.tabs.find((x) => x.id === s.activeTabId);
  return t?.kind === "location" ? t.uri : null;
};

// ---------------------------------------------------------------------------
// Registered components

function NotRegistered({ shell, plugin, id }: { shell: Shell; plugin: string; id: string }) {
  return (
    <div role="status" className="m-2 flex items-center gap-2 rounded-md px-2 py-1 text-xs text-muted-foreground">
      <Icon name="warning" size={13} className="text-warning" />
      <span className="min-w-0 truncate">
        {shell.registry.displayName(plugin)} did not register <code className="font-mono">{id}</code>
      </span>
    </div>
  );
}

function RegisteredView({ shell, plugin, id, slot, props }: { shell: Shell; plugin: string; id: string; slot: string; props?: Readonly<Record<string, unknown>> }) {
  const active = usePluginActive(shell, plugin, `onView:${id}`);
  const Comp = useRegistered(shell.views, id);
  const ctx = shell.host.context(plugin);
  if (!active) return null;
  // Sandboxed views render a host component and need no in-realm context.
  if (!Comp || (!ctx && shell.registry.plugin(plugin)?.frontend !== "sandbox")) return <NotRegistered shell={shell} plugin={plugin} id={id} />;
  const view = <Comp viewId={id} slot={slot} props={props} />;
  return ctx ? <PluginContextProvider ctx={ctx}>{view}</PluginContextProvider> : view;
}

// ---------------------------------------------------------------------------
// Declarative items

function ToolbarButton({ shell, item }: { shell: Shell; item: SlotItem }) {
  const command = typeof item.value.command === "string" ? item.value.command : undefined;
  const info = command ? shell.registry.command(command) : undefined;
  const enablement = useMemo(() => shell.context.compile(info?.enablement), [shell, info]);
  const subscribe = useCallback(
    (cb: () => void) => {
      if (!enablement.keys.length) return () => {};
      const d = shell.context.onDidChange(enablement.keys, cb);
      return () => d.dispose();
    },
    [shell, enablement],
  );
  const enabled = useSyncExternalStore(subscribe, () => shell.context.evaluate(enablement));
  if (!command || !info) return null;
  const shortcut = shell.keybindings.label(command);
  const label = `${String(item.value.title ?? info.title)}${shortcut ? ` (${shortcut})` : ""}`;
  return (
    <IconButton
      icon={item.icon ?? info.icon ?? "command"}
      label={label}
      isDisabled={!enabled}
      onPress={() => void shell.commands.execute(command, item.value.args, { source: "toolbar", reportErrors: true }).catch(() => {})}
    />
  );
}

function interpolate(shell: Shell, text: string): string {
  return text.replace(/\$\{([\w.-]+)\}/g, (_, key: string) => {
    const v = shell.context.get(key);
    return v === undefined || v === null ? "" : Array.isArray(v) ? v.join(", ") : String(v);
  });
}

function StatusText({ shell, item }: { shell: Shell; item: SlotItem }) {
  const text = String(item.value.text ?? "");
  const keys = useMemo(() => [...text.matchAll(/\$\{([\w.-]+)\}/g)].map((m) => m[1]!), [text]);
  const subscribe = useCallback(
    (cb: () => void) => {
      if (!keys.length) return () => {};
      const d = shell.context.onDidChange(keys, cb);
      return () => d.dispose();
    },
    [shell, keys],
  );
  const shown = useSyncExternalStore(subscribe, () => interpolate(shell, text));
  const command = typeof item.value.command === "string" ? item.value.command : undefined;
  const tooltip = typeof item.value.tooltip === "string" ? item.value.tooltip : undefined;
  if (command) {
    return (
      <button
        type="button"
        title={tooltip}
        className="rounded-sm px-1 whitespace-nowrap hover:bg-accent hover:text-foreground"
        onClick={() => void shell.commands.execute(command, item.value.args, { source: "pointer", reportErrors: true }).catch(() => {})}
      >
        {shown}
      </button>
    );
  }
  return (
    <span className="whitespace-nowrap" title={tooltip}>
      {shown}
    </span>
  );
}

function isSidebarItem(v: unknown): v is SidebarItem {
  return !!v && typeof v === "object" && typeof (v as SidebarItem).id === "string" && typeof (v as SidebarItem).label === "string";
}

/** Sidebar row styling shared with plugin sections (places). */
export const SIDEBAR_ROW =
  "flex h-7 w-full min-w-0 items-center gap-2 rounded-md px-2 text-left text-sm text-sidebar-foreground outline-none hover:bg-sidebar-accent/60 focus-visible:ring-2 focus-visible:ring-sidebar-ring/50";

function SidebarSection({ shell, item }: { shell: Shell; item: SlotItem }) {
  const items = Array.isArray(item.value.items) ? item.value.items.filter(isSidebarItem) : [];
  const location = useWorkbenchSlice(shell, activeLocation);
  return (
    <Disclosure title={item.title} variant="section" defaultExpanded>
      <ul className="m-0 flex list-none flex-col gap-px px-2 pb-2" role="list">
        {items.map((it) => {
          const active = !!it.uri && !!location && sameLocation(it.uri, location);
          const run = () => {
            if (it.uri) void shell.workbench.navigate(it.uri);
            else if (it.command) void shell.commands.execute(it.command, it.args, { source: "pointer", reportErrors: true }).catch(() => {});
          };
          return (
            <li key={it.id}>
              <button type="button" className={cn(SIDEBAR_ROW, active && "bg-sidebar-accent font-medium")} aria-current={active ? "page" : undefined} onClick={run} title={it.uri ?? it.label}>
                <Icon name={it.icon ?? "folder"} size={16} className="text-sidebar-primary" />
                <span className="truncate">{it.label}</span>
              </button>
            </li>
          );
        })}
      </ul>
    </Disclosure>
  );
}

// ---------------------------------------------------------------------------
// Slots and items

export function ItemView({ shell, item, props }: { shell: Shell; item: SlotItem; props?: Readonly<Record<string, unknown>> }) {
  let body: ReactNode;
  if (item.component || item.kind === "view") body = <RegisteredView shell={shell} plugin={item.plugin} id={item.id} slot={String(item.value.slot ?? "")} props={props} />;
  else if (item.kind === "toolbarItem") body = <ToolbarButton shell={shell} item={item} />;
  else if (item.kind === "statusBarItem") body = <StatusText shell={shell} item={item} />;
  else body = <SidebarSection shell={shell} item={item} />;
  const compact = item.kind === "toolbarItem" || item.kind === "statusBarItem";
  return (
    <ContributionBoundary shell={shell} plugin={item.plugin} label={item.id} compact={compact}>
      <Suspense fallback={null}>{body}</Suspense>
    </ContributionBoundary>
  );
}

function SlotView({ shell, name, props, empty, className }: SlotProps & { shell: Shell }) {
  const items = useVisibleItems(shell, useSlot(shell, name));
  if (items.length === 0) return <>{empty ?? null}</>;
  const children = items.map((item) => (
    <div key={item.id} className="min-w-0" data-contribution={item.id} data-plugin={item.plugin}>
      <ItemView shell={shell} item={item} props={props} />
    </div>
  ));
  return className ? <div className={className}>{children}</div> : <>{children}</>;
}

function GatedItem({ shell, item, props }: { shell: Shell; item: SlotItem; props?: Readonly<Record<string, unknown>> }) {
  const visible = useVisibleItems(shell, useMemo(() => [item], [item]));
  return visible.length ? <ItemView shell={shell} item={item} props={props} /> : null;
}

// ---------------------------------------------------------------------------
// Tabs: the location view, or plugin tab views

function LocationContent({ shell, visible }: { shell: Shell; visible: boolean }) {
  const viewMode = useWorkbenchSlice(shell, (s) => {
    const t = s.tabs.find((x) => x.id === s.activeTabId);
    return t?.kind === "location" ? t.viewMode : null;
  });
  // While a plugin tab is in front the location view stays mounted (hidden) as it was.
  const lastMode = useRef("");
  if (viewMode) lastMode.current = viewMode;
  const pane = shell.workbench.currentPane();
  const views = shell.registry.items<LocationViewContribution>("atomo.workbench/locationViews");
  const chosen = views.find((v) => v.value.id === lastMode.current) ?? views[0];
  if (!pane) return null;
  if (!chosen) return <EmptyState icon="list" title="No location view" description="Enable a plugin that shows folders, such as List View." />;
  return (
    <ContributionBoundary shell={shell} plugin={chosen.plugin} label={chosen.value.id}>
      <RegisteredLocationView shell={shell} id={chosen.value.id} plugin={chosen.plugin} active={visible} />
    </ContributionBoundary>
  );
}

function RegisteredLocationView({ shell, id, plugin, active }: { shell: Shell; id: string; plugin: string; active: boolean }) {
  const ready = usePluginActive(shell, plugin, `onLocationView:${id}`);
  const Comp = useRegistered(shell.locationViews, id);
  const ctx = shell.host.context(plugin);
  const pane = shell.workbench.currentPane();
  if (!ready || !pane) return null;
  if (!Comp || !ctx) return <NotRegistered shell={shell} plugin={plugin} id={id} />;
  return (
    <PluginContextProvider ctx={ctx}>
      <Comp pane={pane} active={active} />
    </PluginContextProvider>
  );
}

/**
 * Shown over a tab whose resource is not granted (a tab restored with the
 * session). Trusted chrome: pressing it is the user's gesture that runs the
 * tab type's command on the resource, which reopens the tab with access.
 */
function ResourceAccessBar({ shell, plugin, resource, command }: { shell: Shell; plugin: string; resource: TabResource; command?: string }) {
  const name = shell.registry.displayName(plugin);
  const label = basename(resource.uri) || resource.uri;
  const grant = () => void shell.commands.execute(command!, undefined, { source: "pointer", resources: [resource.uri], reportErrors: true }).catch(() => {});
  return (
    <div role="status" className="flex shrink-0 items-center gap-2 border-b border-warning/30 bg-warning/8 px-3 py-1.5 text-xs">
      <Icon name="lock" size={14} className="text-warning" />
      <span className="min-w-0 flex-1 truncate" title={resource.uri}>
        {name} has no access to <strong>{label}</strong> since this tab was restored.
      </span>
      {command && shell.registry.command(command) ? (
        <Button size="s" variant="secondary" onPress={grant}>
          {resource.access === "write" ? "Allow Editing" : "Allow Access"}
        </Button>
      ) : (
        <span className="text-muted-foreground">Reopen it from {name} to grant access.</span>
      )}
    </div>
  );
}

function ViewTabContent({ shell, tab, active }: { shell: Shell; tab: Extract<TabState, { kind: "view" }>; active: boolean }) {
  const owner = shell.registry.items<TabContribution>("atomo.workbench/tabs").find((c) => c.value.id === tab.view);
  const props = useMemo(() => ({ tabId: tab.id, state: tab.state, active, ...(tab.resource ? { resource: tab.resource } : {}) }), [tab.id, tab.state, active, tab.resource]);
  if (!owner) return <EmptyState icon="plugin" title={tab.title} description="The plugin that shows this tab is not enabled." />;
  return (
    <ContributionBoundary shell={shell} plugin={owner.plugin} label={tab.view}>
      {tab.resource && !tab.resource.granted && <ResourceAccessBar shell={shell} plugin={owner.plugin} resource={tab.resource} command={owner.value.command} />}
      <Suspense fallback={null}>
        <RegisteredView shell={shell} plugin={owner.plugin} id={tab.view} slot="tab" props={props} />
      </Suspense>
    </ContributionBoundary>
  );
}

/**
 * The tab in front. Plugin tabs stay mounted while hidden, so switching
 * tabs keeps their state; the location view is mounted once and follows the
 * active location tab.
 */
function TabContentView({ shell }: { shell: Shell }) {
  const tabs = useWorkbenchSlice(shell, (s) => s.tabs.filter((t) => t.kind === "view"));
  const activeTabId = useWorkbenchSlice(shell, (s) => s.activeTabId);
  const hasLocation = useWorkbenchSlice(shell, (s) => s.tabs.some((t) => t.kind === "location"));
  const locationInFront = !tabs.some((t) => t.id === activeTabId);
  return (
    <div className="relative flex min-h-0 min-w-0 flex-1 flex-col">
      {hasLocation && (
        <div className={cn("flex min-h-0 min-w-0 flex-1 flex-col", !locationInFront && "hidden")}>
          <LocationContent shell={shell} visible={locationInFront} />
        </div>
      )}
      {tabs.map((t) =>
        t.kind === "view" ? (
          <div key={t.id} role="tabpanel" aria-label={t.title} className={cn("flex min-h-0 min-w-0 flex-1 flex-col", t.id !== activeTabId && "hidden")}>
            <ViewTabContent shell={shell} tab={t} active={t.id === activeTabId} />
          </div>
        ) : null,
      )}
    </div>
  );
}

interface SlotComponents {
  Slot: ComponentType<SlotProps>;
  Item: ComponentType<{ item: SlotItem; props?: Readonly<Record<string, unknown>> }>;
  TabContent: ComponentType;
}

const bound = new WeakMap<Shell, SlotComponents>();

/** The `ctx.slots` components, bound to a shell. */
export function slotComponents(shell: Shell): SlotComponents {
  let c = bound.get(shell);
  if (!c) {
    c = {
      Slot: (p: SlotProps) => <SlotView shell={shell} {...p} />,
      Item: ({ item, props }) => <GatedItem shell={shell} item={item} props={props} />,
      TabContent: () => <TabContentView shell={shell} />,
    };
    bound.set(shell, c);
  }
  return c;
}

// ---------------------------------------------------------------------------
// The root: the active layout (`atomo.workbench/layouts`, exclusive)

export function RootLayout({ shell }: { shell: Shell }) {
  const subscribe = useCallback(
    (cb: () => void) => {
      const a = shell.settings.onDidChange(["workbench.layout"], cb);
      const b = shell.registry.onDidChange(cb);
      return () => {
        a.dispose();
        b.dispose();
      };
    },
    [shell],
  );
  // The snapshot must be a primitive: `registry.items` builds new objects on
  // every call, and an unstable snapshot makes React re-render forever.
  const layoutKey = useSyncExternalStore(subscribe, () => {
    const layouts = shell.registry.items<{ id: string }>("atomo.workbench/layouts");
    const wanted = shell.settings.get<string>("workbench.layout");
    const l = layouts.find((x) => x.value.id === wanted) ?? layouts[0];
    return l ? `${l.plugin}\u0000${l.value.id}` : "";
  });
  const layout = useMemo(() => {
    if (!layoutKey) return null;
    const [plugin = "", id = ""] = layoutKey.split("\u0000");
    return { plugin, value: { id } };
  }, [layoutKey]);
  if (!layout) {
    return <EmptyState icon="warning" title="No layout" description="Enable “Default Layout” (atomo.layout-default) in the plugin settings to continue." />;
  }
  return (
    <ContributionBoundary key={layout.value.id} shell={shell} plugin={layout.plugin} label={layout.value.id}>
      <RegisteredView shell={shell} plugin={layout.plugin} id={layout.value.id} slot="root" />
    </ContributionBoundary>
  );
}

export type { ViewProps };
