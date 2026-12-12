// The Plugins tab: a filterable list of plugins and the selected plugin's details.

import { useEffect, useMemo, useState } from "react";
import { tabViewProps, usePluginContext, useRegistry, type PluginInfo, type RegistrySnapshot, type ViewProps } from "@atomo/sdk";
import { Badge, EmptyState, Icon, SearchField, Split, Text, cn } from "@atomo/ui";
import { Details } from "./Details";
import { byApprovalThenName, matches, stateTone } from "./model";

const whole = (s: RegistrySnapshot) => s;

function iconOf(p: PluginInfo): string {
  if (p.hasBackend) return "terminal";
  return p.frontend ? "plugin" : "document";
}

function PluginRow({ plugin, selected, onSelect }: { plugin: PluginInfo; selected: boolean; onSelect(): void }) {
  return (
    <button
      type="button"
      role="option"
      aria-selected={selected}
      data-plugin={plugin.id}
      className={cn(
        "flex w-full min-w-0 items-center gap-2.5 rounded-md px-2 py-1.5 text-left outline-none focus-visible:ring-2 focus-visible:ring-sidebar-ring/50",
        selected ? "bg-sidebar-accent" : "hover:bg-sidebar-accent/60",
      )}
      onClick={onSelect}
    >
      <Icon name={iconOf(plugin)} size={16} className="text-muted-foreground" />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-sm font-medium">{plugin.displayName || plugin.id}</span>
        <span className="truncate font-mono text-2xs text-muted-foreground">{plugin.id}</span>
      </span>
      <span className="flex shrink-0 gap-1">
        {plugin.tier !== "core" && <Badge tone="info">{plugin.tier}</Badge>}
        {plugin.needsConsent ? (
          <Badge tone="warning">needs approval</Badge>
        ) : (
          plugin.state !== "active" && plugin.state !== "resolved" && <Badge tone={stateTone(plugin.state)}>{plugin.state}</Badge>
        )}
      </span>
    </button>
  );
}

export function PluginsView(view: ViewProps) {
  const ctx = usePluginContext();
  const tab = tabViewProps(view);
  const requested = (tab?.state as { plugin?: unknown } | undefined)?.plugin;
  const snapshot = useRegistry(whole);
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<string | null>(typeof requested === "string" ? requested : null);
  const visible = useMemo(
    () => snapshot.plugins.filter((p) => matches(p, query)).sort(byApprovalThenName),
    [snapshot, query],
  );

  // `atomo.plugins-ui.show {plugin}` on an open tab selects that plugin.
  useEffect(() => {
    if (typeof requested === "string") setSelected(requested);
  }, [requested]);
  useEffect(() => {
    if (!selected || !snapshot.plugins.some((p) => p.id === selected)) setSelected(visible[0]?.id ?? null);
  }, [visible, selected, snapshot]);
  useEffect(() => {
    if (tab && selected && requested !== selected) ctx.workbench.updateTab(tab.tabId, { state: { plugin: selected } });
    // Only when the selection changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selected]);

  const current = snapshot.plugins.find((p) => p.id === selected) ?? null;
  const problems = snapshot.plugins.filter((p) => p.state === "invalid" || p.state === "failed" || p.state === "unresolved").length;
  const waiting = snapshot.plugins.filter((p) => p.needsConsent).length;

  const move = (delta: number) => {
    const at = visible.findIndex((p) => p.id === selected);
    const next = visible[Math.max(0, Math.min(visible.length - 1, at + delta))];
    if (next) setSelected(next.id);
  };

  return (
    <Split defaultSize={300} minSize={220} maxSize={440} separatorLabel="Resize plugin list" className="h-full">
      <div className="flex h-full min-h-0 flex-col bg-sidebar" data-focus-part="sidebar">
        <div className="flex flex-col gap-1.5 p-3">
          <SearchField
            aria-label="Filter plugins"
            placeholder={`Filter ${snapshot.plugins.length} plugins`}
            value={query}
            onChange={setQuery}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                e.preventDefault();
                move(e.key === "ArrowDown" ? 1 : -1);
              }
            }}
          />
          {waiting > 0 && (
            <Text size="xs" tone="warning">
              {waiting} plugin{waiting === 1 ? " needs" : "s need"} your approval (listed first)
            </Text>
          )}
          {problems > 0 && (
            <Text size="xs" tone="danger">
              {problems} plugin{problems === 1 ? "" : "s"} with problems
            </Text>
          )}
        </div>
        <div
          role="listbox"
          aria-label="Plugins"
          tabIndex={-1}
          className="flex min-h-0 flex-1 flex-col gap-px overflow-y-auto px-2 pb-2"
          onKeyDown={(e) => {
            if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              e.preventDefault();
              move(e.key === "ArrowDown" ? 1 : -1);
            }
          }}
        >
          {visible.map((p) => (
            <PluginRow key={p.id} plugin={p} selected={p.id === selected} onSelect={() => setSelected(p.id)} />
          ))}
          {visible.length === 0 && <EmptyState icon="plugin" title="No plugins match" />}
        </div>
      </div>
      <div className="h-full min-w-0 overflow-y-auto">{current ? <Details plugin={current} snapshot={snapshot} /> : <EmptyState icon="plugin" title="Select a plugin" />}</div>
    </Split>
  );
}
