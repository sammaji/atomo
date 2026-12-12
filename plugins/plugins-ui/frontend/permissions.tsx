// The per-plugin consent banner and the Permissions and Activity sections:
// a pending consent with what it asks for (or its diff), what the plugin may
// do and why, every grant with revoke, and what it actually did (broker
// decisions and operations it ran).

import { useCallback, useEffect, useState } from "react";
import { usePluginContext, type PluginInfo } from "@atomo/sdk";
import { Badge, Banner, Button, Disclosure, EmptyState, Text } from "@atomo/ui";
import type { AuditEntry } from "../../../packages/shell/src/protocol/generated/AuditEntry";
import type { OpActivityEntry } from "../../../packages/shell/src/protocol/generated/OpActivityEntry";
import { describeGrant, displayResource, grantLifetime, riskTone, type Grant, type PermissionSummary } from "../../permissions/frontend/model";
import { activityOf, type ActivityRow } from "./model";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

const LIST = "m-0 flex list-none flex-col divide-y rounded-lg border bg-card p-0";
const ROW = "flex items-center justify-between gap-3 px-3 py-2";

/**
 * A plugin held until the user reviews its permissions: what it asks for and
 * the decision, at the top of its page.
 */
export function ConsentBanner({ plugin }: { plugin: PluginInfo }) {
  const ctx = usePluginContext();
  const [summary, setSummary] = useState<PermissionSummary | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let live = true;
    ctx.kernel.call<PermissionSummary>("broker.summary", { plugin: plugin.id }).then(
      (s) => live && setSummary(s),
      () => live && setSummary(null),
    );
    return () => {
      live = false;
    };
  }, [ctx, plugin.id, plugin.needsConsent]);

  const consent = async (decision: "allow" | "deny") => {
    if (decision === "deny") {
      const ok = await ctx.ui.confirm({
        title: `Turn off ${plugin.displayName || plugin.id}?`,
        message: "It stays off until you allow its permissions.",
        confirmLabel: "Don’t allow",
        destructive: true,
      });
      if (!ok) return;
    }
    setBusy(true);
    try {
      await ctx.kernel.call("broker.consent", { plugin: plugin.id, decision });
    } catch (e) {
      ctx.ui.notify({ kind: "error", message: "Could not update the plugin", detail: message(e) });
    } finally {
      setBusy(false);
    }
  };

  if (!plugin.needsConsent) return null;
  const update = !!summary && (summary.added.length > 0 || summary.addedDependencies.length > 0);
  const lines = summary ? (update ? summary.added : summary.lines) : [];
  return (
    <Banner
      tone="warning"
      title={update ? "This update asks for more than you approved" : "Off until you review its permissions"}
      actions={
        <>
          <Button size="s" variant="secondary" isDisabled={busy} onPress={() => void consent("deny")}>
            Don’t allow
          </Button>
          <Button size="s" variant="primary" isDisabled={busy || !summary} onPress={() => void consent("allow")}>
            {update ? "Allow update" : "Allow"}
          </Button>
        </>
      }
    >
      {summary?.needsNoPermissions ? (
        <Text as="p">It needs no permissions: it only sees what you hand it.</Text>
      ) : (
        <ul className="m-0 flex list-none flex-col gap-1 p-0">
          {lines.map((l, i) => (
            <li key={`${l.right}:${i}`} className="flex items-start gap-2">
              <Badge tone={riskTone(l.risk)} className="mt-0.5 shrink-0">
                {l.kind === "intent" ? "when you ask" : l.kind === "optional" ? "may ask" : "always"}
              </Badge>
              <span className="flex min-w-0 flex-col">
                <Text>{l.text}</Text>
                {l.reason && (
                  <Text size="s" tone="muted">
                    {l.reason}
                  </Text>
                )}
              </span>
            </li>
          ))}
        </ul>
      )}
      {summary && update && summary.addedDependencies.length > 0 && <Text as="p">New dependencies: {summary.addedDependencies.join(", ")}</Text>}
    </Banner>
  );
}

export function PermissionsSection({ plugin }: { plugin: PluginInfo }) {
  const ctx = usePluginContext();
  const [summary, setSummary] = useState<PermissionSummary | null>(null);
  const [grants, setGrants] = useState<Grant[]>([]);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const [s, g] = await Promise.all([
        ctx.kernel.call<PermissionSummary>("broker.summary", { plugin: plugin.id }),
        ctx.kernel.call<Grant[]>("broker.grants", { plugin: plugin.id }),
      ]);
      setSummary(s);
      setGrants(g);
      setError(null);
    } catch (e) {
      setError(message(e));
    }
  }, [ctx, plugin.id]);

  useEffect(() => {
    void load();
    const sub = ctx.events.subscribe(["broker.grantsChanged", "registry.changed"], (ev) => {
      const who = (ev.payload as { plugin?: string } | null)?.plugin;
      if (ev.topic !== "broker.grantsChanged" || who === plugin.id) void load();
    });
    return () => sub.dispose();
  }, [ctx, load, plugin.id]);

  const revoke = async (g: Grant) => {
    try {
      await ctx.kernel.call("broker.revoke", { grantId: g.id });
    } catch (e) {
      ctx.ui.notify({ kind: "error", message: "Could not revoke the permission", detail: message(e) });
    }
  };

  const standing = grants.filter((g) => g.kind === "standing");
  const live = grants.filter((g) => g.kind === "intent");
  const core = plugin.tier === "core";

  return (
    <Disclosure title="Permissions" defaultExpanded>
      <div className="flex flex-col gap-3 pt-1 pb-2">
      {error && <Banner tone="danger" title="Could not load permissions">{error}</Banner>}
      {summary &&
        (summary.needsNoPermissions ? (
          <div className="flex items-center gap-2">
            <Badge tone="success">Needs no permissions</Badge>
            <Text tone="muted">{core ? "Built in." : "It only sees what you hand it."}</Text>
          </div>
        ) : (
          <ul className={LIST}>
            {summary.lines.map((l, i) => (
              <li key={i} className="flex items-start gap-2.5 px-3 py-2">
                <Badge tone={riskTone(l.risk)} className="mt-0.5 shrink-0">
                  {l.kind === "intent" ? "when you ask" : l.kind === "optional" ? "may ask" : "always"}
                </Badge>
                <span className="flex min-w-0 flex-col">
                  <Text>{l.text}</Text>
                  {l.reason && (
                    <Text size="s" tone="muted">
                      {l.reason}
                    </Text>
                  )}
                </span>
              </li>
            ))}
          </ul>
        ))}
      {core && (
        <Text size="s" tone="muted">
          Built-in plugins are part of the app; they act for you only with your own permissions.
        </Text>
      )}
      <Text weight="semibold" size="s">
        Granted ({standing.length})
      </Text>
      {standing.length === 0 ? (
        <Text tone="muted" size="s">
          Nothing granted.
        </Text>
      ) : (
        <ul className={LIST}>
          {standing.map((g) => (
            <li key={g.id} className={ROW}>
              <span className="flex min-w-0 flex-col">
                <span className="flex items-center gap-2">
                  <Text truncate>{describeGrant(g, ctx.env.homeUri)}</Text>
                  {g.overridesDenylist && <Badge tone="danger">protected location</Badge>}
                </span>
                <Text size="s" tone="muted">
                  {grantLifetime(g)}
                </Text>
              </span>
              <Button size="s" variant="secondary" onPress={() => void revoke(g)}>
                Revoke
              </Button>
            </li>
          ))}
        </ul>
      )}
      {live.length > 0 && (
        <>
          <Text weight="semibold" size="s">
            In use now ({live.length})
          </Text>
          <ul className={LIST}>
            {live.map((g) => (
              <li key={g.id} className={ROW}>
                <span className="flex min-w-0 flex-col">
                  <Text truncate>{describeGrant(g, ctx.env.homeUri)}</Text>
                  <Text size="s" tone="muted">
                    {grantLifetime(g)}
                  </Text>
                </span>
                <Button size="s" variant="secondary" onPress={() => void revoke(g)}>
                  End
                </Button>
              </li>
            ))}
          </ul>
        </>
      )}
      </div>
    </Disclosure>
  );
}

function Row({ row, homeUri }: { row: ActivityRow; homeUri: string }) {
  const time = new Date(row.timeMs).toLocaleString();
  if (row.kind === "op") {
    return (
      <li className="flex items-center gap-2 px-3 py-1.5">
        <Text size="s" tone="muted" className="w-40 shrink-0 tabular-nums">
          {time}
        </Text>
        <Text truncate className="flex-1">
          {row.entry.summary}
        </Text>
        {row.entry.undoable && (
          <Text size="s" tone="muted">
            undoable
          </Text>
        )}
        <Badge tone={row.entry.state === "completed" ? "success" : row.entry.state === "failed" ? "danger" : "neutral"}>{row.entry.state}</Badge>
      </li>
    );
  }
  const e = row.entry;
  const tone = e.decision.startsWith("allow") || e.decision === "grant" ? "success" : e.decision === "prompt" ? "info" : e.decision === "revoke" ? "neutral" : "danger";
  return (
    <li className="flex items-center gap-2 px-3 py-1.5">
      <Text size="s" tone="muted" className="w-40 shrink-0 tabular-nums">
        {time}
      </Text>
      <Badge tone={tone}>{e.decision}</Badge>
      <Text mono size="s">
        {e.right}
      </Text>
      <Text size="s" truncate className="flex-1" title={e.reason ?? undefined}>
        {displayResource(e.resource, homeUri)}
        {e.reason ? ` — ${e.reason}` : ""}
      </Text>
    </li>
  );
}

export function ActivitySection({ plugin }: { plugin: PluginInfo }) {
  const ctx = usePluginContext();
  const [rows, setRows] = useState<ActivityRow[] | null>(null);
  const load = useCallback(async () => {
    const [audit, ops] = await Promise.all([
      ctx.kernel.call<AuditEntry[]>("broker.audit", { plugin: plugin.id, limit: 100 }).catch(() => []),
      ctx.kernel.call<OpActivityEntry[]>("ops.activity", { limit: 500 }).catch(() => []),
    ]);
    setRows(activityOf(plugin.id, audit, ops, 100));
  }, [ctx, plugin.id]);
  useEffect(() => {
    void load();
    const sub = ctx.events.subscribe(["broker.grantsChanged", "ops.completed", "ops.failed"], () => void load());
    return () => sub.dispose();
  }, [ctx, load]);
  return (
    <Disclosure title="Activity" defaultExpanded={false}>
      {rows === null ? (
        <Text tone="muted" className="block py-2">
          Loading…
        </Text>
      ) : rows.length === 0 ? (
        <EmptyState icon="clock" title="Nothing recorded" />
      ) : (
        <ul className={LIST}>
          {rows.map((r) => (
            <Row key={r.key} row={r} homeUri={ctx.env.homeUri} />
          ))}
        </ul>
      )}
    </Disclosure>
  );
}
