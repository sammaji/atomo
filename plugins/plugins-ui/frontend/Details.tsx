// One plugin's details: state, halves, dependencies, permissions, activity,
// owned extension points and contributions, with enable/disable, reload and
// a link to its settings page.

import { useMemo, useState, useSyncExternalStore } from "react";
import { usePluginContext, type PluginInfo, type RegistrySnapshot } from "@atomo/sdk";
import { Badge, Banner, Button, Code, Disclosure, Heading, PropertyList, Switch, Table, Text } from "@atomo/ui";
import { contributionsOf, dependents, stateTone } from "./model";
import { ActivitySection, ConsentBanner, PermissionsSection } from "./permissions";

const LAYOUT_POINT = "atomo.workbench/layouts";

const errorMessage = (e: unknown) => (e instanceof Error ? e.message : String(e));

function useFrontendState(id: string): { state: string; error: string | null } | undefined {
  const ctx = usePluginContext();
  const subscribe = useMemo(
    () => (cb: () => void) => {
      const d = ctx.shell.onFrontendStateChange(cb);
      return () => d.dispose();
    },
    [ctx],
  );
  // A string snapshot keeps useSyncExternalStore stable between changes.
  const raw = useSyncExternalStore(subscribe, () => {
    const s = ctx.shell.frontendState(id);
    return s ? `${s.state}\u0000${s.error ?? ""}` : "";
  });
  if (!raw) return undefined;
  const [state, error] = raw.split("\u0000");
  return { state: state!, error: error || null };
}

export function Details({ plugin, snapshot }: { plugin: PluginInfo; snapshot: RegistrySnapshot }) {
  const ctx = usePluginContext();
  const frontend = useFrontendState(plugin.id);
  const [busy, setBusy] = useState(false);
  const groups = useMemo(() => contributionsOf(snapshot, plugin.id), [snapshot, plugin.id]);
  const owned = snapshot.extensionPoints.filter((p) => p.owner === plugin.id);
  const usedBy = dependents(snapshot, plugin.id);
  const hasSettings = Object.values(snapshot.settings).some((s) => s.plugin === plugin.id);
  const enabled = plugin.state !== "disabled";
  const self = plugin.id === ctx.plugin.id;
  const name = plugin.displayName || plugin.id;

  const setEnabled = async (next: boolean) => {
    if (next && plugin.needsConsent) {
      // Turning it on is the same decision as allowing its permissions: ask with the consent dialog.
      void ctx.commands.execute("atomo.permissions.review", { plugin: plugin.id }, { source: "pointer" }).catch(() => {});
      return;
    }
    if (!next) {
      const deps = usedBy.filter((p) => p.state !== "disabled");
      const isLayout = (snapshot.contributions[LAYOUT_POINT] ?? []).some((c) => c.plugin === plugin.id);
      const reasons = [
        deps.length ? `${deps.map((d) => d.displayName || d.id).join(", ")} depend${deps.length === 1 ? "s" : ""} on it and will stop working.` : "",
        isLayout ? "It provides a window layout; without a layout the window is empty." : "",
        owned.length ? `It owns ${owned.length} extension point${owned.length === 1 ? "" : "s"}; contributions to them stop working.` : "",
      ].filter(Boolean);
      if (reasons.length) {
        const ok = await ctx.ui.confirm({ title: `Disable ${name}?`, message: reasons.join(" "), confirmLabel: "Disable", destructive: true });
        if (!ok) return;
      }
    }
    setBusy(true);
    try {
      await ctx.kernel.call("plugins.setEnabled", { id: plugin.id, enabled: next });
    } catch (e) {
      ctx.ui.notify({ kind: "error", message: `Could not ${next ? "enable" : "disable"} ${name}`, detail: errorMessage(e) });
    } finally {
      setBusy(false);
    }
  };

  const reload = async () => {
    try {
      await ctx.shell.reloadPlugin(plugin.id);
      ctx.ui.notify({ kind: "success", message: `Restarted ${name}`, timeoutMs: 2500 });
    } catch (e) {
      ctx.ui.notify({ kind: "error", message: `Could not restart ${name}`, detail: errorMessage(e) });
    }
  };

  const halves = [plugin.hasBackend ? "backend" : null, plugin.frontend ? `frontend (${plugin.frontend})` : null].filter(Boolean).join(" + ") || "declarative (no code)";
  const contributionCount = groups.reduce((n, g) => n + g.items.length, 0);

  return (
    <div className="mx-auto flex max-w-3xl flex-col gap-4 px-6 py-5 select-text">
      <header className="flex items-start justify-between gap-4">
        <div className="flex min-w-0 flex-col gap-1">
          <Heading level={2} className="truncate">
            {name}
          </Heading>
          <Text tone="muted" mono size="s" truncate>
            {plugin.id} · v{plugin.version || "?"}
          </Text>
          <div className="mt-1 flex flex-wrap gap-1.5">
            <Badge tone={plugin.needsConsent ? "warning" : stateTone(plugin.state)}>{plugin.needsConsent ? "needs approval" : plugin.state}</Badge>
            <Badge tone={plugin.tier === "core" ? "neutral" : "info"}>{plugin.tier}</Badge>
            {frontend && frontend.state !== "inactive" && <Badge tone={stateTone(plugin.state, frontend.state)}>frontend {frontend.state}</Badge>}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {hasSettings && (
            <Button size="s" icon="settings" onPress={() => void ctx.commands.execute("atomo.settings-ui.show", { page: plugin.id })}>
              Settings
            </Button>
          )}
          {plugin.frontend && enabled && (
            <Button size="s" icon="refresh" onPress={() => void reload()}>
              Restart
            </Button>
          )}
          <Switch isSelected={enabled} isDisabled={busy || self || plugin.state === "invalid"} onChange={(v) => void setEnabled(v)}>
            {enabled ? "On" : "Off"}
          </Switch>
        </div>
      </header>
      <ConsentBanner plugin={plugin} />
      {plugin.description && <Text tone="muted">{plugin.description}</Text>}
      {plugin.error && !plugin.needsConsent && (
        <Banner tone="danger" title={plugin.state === "invalid" ? "Invalid" : "Error"}>
          <Code>{plugin.error}</Code>
        </Banner>
      )}
      {frontend?.state === "failed" && (
        <Banner tone="danger" title="The frontend half failed" actions={<Button size="s" onPress={() => void reload()}>Restart</Button>}>
          <Code>{frontend.error}</Code>
        </Banner>
      )}
      {plugin.warnings.length > 0 && (
        <Banner tone="warning" title={`${plugin.warnings.length} warning${plugin.warnings.length === 1 ? "" : "s"}`}>
          <ul className="m-0 flex list-disc flex-col gap-0.5 pl-4">
            {plugin.warnings.map((w) => (
              <li key={w}>{w}</li>
            ))}
          </ul>
        </Banner>
      )}
      <div className="rounded-lg border bg-card p-4">
        <PropertyList
          items={[
            { label: "Runs as", value: halves },
            { label: "Depends on", value: plugin.dependencies.length ? plugin.dependencies.join(", ") : "nothing" },
            { label: "Used by", value: usedBy.map((p) => p.id).join(", ") || "nothing" },
            { label: "Starts", value: plugin.activationEvents.length ? <Code>{plugin.activationEvents.join("  ")}</Code> : "when one of its contributions is used" },
          ]}
        />
      </div>
      <PermissionsSection plugin={plugin} />
      <ActivitySection plugin={plugin} />
      {owned.length > 0 && (
        <Disclosure title={`Extension points it owns (${owned.length})`} defaultExpanded>
          <Table
            aria-label="Extension points"
            rows={owned}
            rowKey={(p) => p.id}
            columns={[
              { id: "id", header: "Point", cell: (p) => <Code>{p.id}</Code> },
              { id: "resolution", header: "Resolution", cell: (p) => <Badge>{p.resolution}</Badge> },
              { id: "description", header: "Description", cell: (p) => <Text tone="muted" size="s">{p.description}</Text>, className: "whitespace-normal" },
            ]}
          />
        </Disclosure>
      )}
      <Disclosure title={`Contributions (${contributionCount})`} defaultExpanded>
        {groups.length === 0 ? (
          <Text tone="muted">None</Text>
        ) : (
          <Table
            aria-label="Contributions"
            rows={groups}
            rowKey={(g) => g.point}
            columns={[
              { id: "point", header: "Extension point", cell: (g) => <Text mono size="s">{g.point}</Text>, className: "align-top" },
              {
                id: "items",
                header: "Items",
                className: "whitespace-normal",
                cell: (g) => (
                  <ul className="m-0 flex list-none flex-col gap-0.5 p-0">
                    {g.items.map((i, n) => (
                      <li key={`${i}:${n}`} className="font-mono text-xs">
                        {i}
                      </li>
                    ))}
                  </ul>
                ),
              },
            ]}
          />
        )}
      </Disclosure>
    </div>
  );
}
