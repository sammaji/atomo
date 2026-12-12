// The Settings tab: a sidebar of pages (General, then every plugin that
// declares settings) and a page of schema-generated fields. Edits are staged;
// Save writes them with `settings.save`, which validates them all first and
// then restarts the plugin so it picks them up.

import { useCallback, useEffect, useMemo, useState, useSyncExternalStore } from "react";
import {
  AtomoError,
  tabViewProps,
  usePluginContext,
  useRegistry,
  type AuthStatus,
  type PluginContext,
  type RegistrySnapshot,
  type SaveSettingsParams,
  type SaveSettingsResult,
  type ViewProps,
} from "@atomo/sdk";
import { Badge, Button, EmptyState, FormField, Icon, IconButton, SearchField, Spinner, Text, TextField, cn } from "@atomo/ui";
import {
  GENERAL_PAGE,
  fieldErrors,
  isModified,
  matchesSetting,
  needsJsonEditor,
  parseJson,
  settingsPages,
  shownValue,
  stage,
  stageDefaults,
  valuesByPlugin,
  type Draft,
  type SettingEntry,
  type SettingsPage,
} from "./model";

const whole = (s: RegistrySnapshot) => s;

/** Saved settings, re-read whenever any setting changes. */
function useSavedSettings(ctx: PluginContext): Readonly<Record<string, unknown>> {
  const subscribe = useCallback(
    (cb: () => void) => {
      const d = ctx.settings.onDidChange(null, cb);
      return () => d.dispose();
    },
    [ctx],
  );
  return useSyncExternalStore(subscribe, () => ctx.settings.all());
}

function JsonField({ entry, value, error, onChange }: { entry: SettingEntry; value: unknown; error?: string; onChange(v: unknown): void }) {
  const text = JSON.stringify(value ?? null, null, 2);
  const [draft, setDraft] = useState<string | null>(null);
  const [parseError, setParseError] = useState<string | null>(null);
  return (
    <TextField
      aria-label={entry.schema.title ?? entry.key}
      mono
      value={draft ?? text}
      isInvalid={!!(parseError ?? error)}
      errorMessage={parseError ?? error}
      className="w-72"
      onChange={(v) => {
        setDraft(v);
        setParseError(null);
      }}
      onBlur={() => {
        if (draft === null) return;
        const parsed = parseJson(draft);
        if (!parsed.ok) {
          setParseError(`Invalid JSON: ${parsed.error}`);
          return;
        }
        setDraft(null);
        onChange(parsed.value);
      }}
    />
  );
}

function SettingRow({ entry, saved, draft, error, onStage }: { entry: SettingEntry; saved: unknown; draft: Draft; error?: string; onStage(entry: SettingEntry, value: unknown): void }) {
  const value = shownValue(entry, saved, draft);
  const staged = Object.prototype.hasOwnProperty.call(draft, entry.key);
  const modified = isModified(value, entry.default);
  const accessory = (
    <>
      {staged && <span className="size-1.5 rounded-full bg-primary" title="Changed, not saved" />}
      {modified && (
        <IconButton icon="reset" size="s" label="Reset to default" className="-my-1 opacity-0 group-hover/row:opacity-100 focus-visible:opacity-100" onPress={() => onStage(entry, undefined)} />
      )}
    </>
  );
  return (
    <div id={`setting-${entry.key}`} className={cn("group/row border-l-2 px-4", staged ? "border-primary" : "border-transparent")}>
      {needsJsonEditor(entry.schema) ? (
        <div className="flex items-start justify-between gap-6 py-2.5">
          <div className="flex min-w-0 flex-col gap-0.5">
            <div className="flex items-center gap-2 text-sm font-medium">
              {entry.schema.title ?? entry.key}
              {accessory}
            </div>
            {entry.schema.description && <p className="m-0 text-xs text-muted-foreground">{entry.schema.description}</p>}
          </div>
          <JsonField entry={entry} value={value} error={error} onChange={(v) => onStage(entry, v)} />
        </div>
      ) : (
        <FormField name={entry.key} schema={entry.schema} value={value} error={error} accessory={accessory} layout="row" onChange={(v) => onStage(entry, v)} />
      )}
      <Text size="xs" tone="subtle" mono className="-mt-1.5 block pb-2">
        {entry.key}
      </Text>
    </div>
  );
}

function PageNav({ pages, current, dirty, onSelect }: { pages: SettingsPage[]; current: string; dirty: ReadonlySet<string>; onSelect(id: string): void }) {
  return (
    <nav aria-label="Settings pages" className="flex flex-col gap-px">
      {pages.map((p) => (
        <button
          key={p.id}
          type="button"
          aria-current={p.id === current ? "page" : undefined}
          className={cn(
            "flex h-7 items-center gap-2 rounded-md px-2 text-left text-sm outline-none hover:bg-sidebar-accent/60 focus-visible:ring-2 focus-visible:ring-sidebar-ring/50",
            p.id === current && "bg-sidebar-accent font-medium",
          )}
          onClick={() => onSelect(p.id)}
        >
          <Icon name={p.id === GENERAL_PAGE ? "settings" : "plugin"} size={15} className="text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate">{p.title}</span>
          {dirty.has(p.id) && <span className="size-1.5 shrink-0 rounded-full bg-primary" aria-label="unsaved changes" />}
        </button>
      ))}
    </nav>
  );
}

async function savePlugin(ctx: PluginContext, plugin: string, values: Record<string, unknown>): Promise<void> {
  try {
    await ctx.kernel.call<SaveSettingsResult>("settings.save", { plugin, values } satisfies SaveSettingsParams);
  } catch (e) {
    if (!(e instanceof AtomoError) || e.code !== "not_found") throw e;
    // A kernel without `settings.save`: write one by one and restart the frontend half ourselves.
    for (const [key, value] of Object.entries(values)) await ctx.settings.set(key, value === null ? undefined : value);
    await ctx.shell.reloadPlugin(plugin);
  }
}

interface AuthProvider {
  id: string;
  title: string;
}

function authProviders(snapshot: RegistrySnapshot, plugin: string): AuthProvider[] {
  return (snapshot.contributions["atomo.auth/providers"] ?? [])
    .filter((c) => c.plugin === plugin && Array.isArray(c.value))
    .flatMap((c) => c.value as unknown[])
    .filter((v): v is AuthProvider => !!v && typeof (v as AuthProvider).id === "string")
    .map((v) => ({ id: v.id, title: typeof v.title === "string" ? v.title : v.id }));
}

/**
 * Sign-in rows for the accounts a plugin declares. Pressing Sign In is the
 * user's own gesture in trusted chrome, so the shell authorizes for the plugin.
 */
function AccountRow({ ctx, plugin, provider }: { ctx: PluginContext; plugin: string; provider: AuthProvider }) {
  const [status, setStatus] = useState<AuthStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const refresh = useCallback(() => {
    ctx.kernel.call<AuthStatus>("auth.status", { provider: provider.id, plugin }).then(setStatus, () => setStatus({ signedIn: false }));
  }, [ctx, plugin, provider.id]);
  useEffect(refresh, [refresh]);
  const run = (method: "auth.authorize" | "auth.signOut") => {
    setBusy(true);
    ctx.kernel
      .call(method, { provider: provider.id, plugin })
      .catch((e: unknown) => ctx.ui.notify({ kind: "error", message: method === "auth.authorize" ? `Could not sign in to ${provider.title}` : `Could not sign out of ${provider.title}`, detail: e instanceof Error ? e.message : String(e) }))
      .finally(() => {
        setBusy(false);
        refresh();
      });
  };
  return (
    <div className="flex items-center gap-3 px-4 py-3">
      <Icon name="user" size={16} className="text-muted-foreground" />
      <div className="min-w-0 flex-1">
        <div className="text-sm font-medium">{provider.title}</div>
        <div className="truncate text-xs text-muted-foreground">{status === null ? "Checking…" : status.signedIn ? `Signed in${status.account ? ` as ${status.account}` : ""}` : "Not signed in"}</div>
      </div>
      {status?.signedIn ? (
        <Button size="s" icon="sign-out" isDisabled={busy} onPress={() => run("auth.signOut")}>
          Sign Out
        </Button>
      ) : (
        <Button size="s" variant="primary" icon="sign-in" isDisabled={busy || status === null} onPress={() => run("auth.authorize")}>
          Sign In
        </Button>
      )}
    </div>
  );
}

export function SettingsView(view: ViewProps) {
  const ctx = usePluginContext();
  const tab = tabViewProps(view);
  const snapshot = useRegistry(whole);
  const saved = useSavedSettings(ctx);
  const pages = useMemo(() => settingsPages(snapshot), [snapshot]);
  const entries = useMemo(() => pages.flatMap((p) => p.entries), [pages]);
  const initialPage = (tab?.state as { page?: unknown } | undefined)?.page;
  const [pageId, setPageId] = useState(typeof initialPage === "string" ? initialPage : (pages[0]?.id ?? GENERAL_PAGE));
  const [query, setQuery] = useState("");
  const [draft, setDraft] = useState<Draft>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [saving, setSaving] = useState(false);

  const page = pages.find((p) => p.id === pageId) ?? pages[0];
  const searching = query.trim().length > 0;
  const shown = searching ? entries.filter((e) => matchesSetting(e, query)) : (page?.entries ?? []);
  const dirtyKeys = Object.keys(draft);
  const dirtyPages = useMemo(() => new Set(pages.filter((p) => p.entries.some((e) => e.key in draft)).map((p) => p.id)), [pages, draft]);

  // `atomo.settings-ui.show {page}` on an open tab switches its page.
  useEffect(() => {
    if (typeof initialPage === "string") setPageId(initialPage);
  }, [initialPage]);

  useEffect(() => {
    if (tab && page && (tab.state as { page?: unknown } | undefined)?.page !== page.id) ctx.workbench.updateTab(tab.tabId, { state: { page: page.id } });
    // Only when the page changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [page?.id]);

  const onStage = (entry: SettingEntry, value: unknown) => {
    setDraft((d) => stage(d, entry, value, saved[entry.key]));
    setErrors(({ [entry.key]: _cleared, ...rest }) => rest);
  };

  const save = async () => {
    setSaving(true);
    const nextErrors: Record<string, string> = {};
    let remaining: Draft = draft;
    const restarted: string[] = [];
    for (const [plugin, values] of valuesByPlugin(entries, draft)) {
      try {
        await savePlugin(ctx, plugin, values);
        remaining = Object.fromEntries(Object.entries(remaining).filter(([k]) => !(k in values)));
        restarted.push(snapshot.plugins.find((p) => p.id === plugin)?.displayName || plugin);
      } catch (e) {
        const perField = fieldErrors(e);
        if (perField) Object.assign(nextErrors, perField);
        else ctx.ui.notify({ kind: "error", message: "Could not save settings", detail: e instanceof Error ? e.message : String(e) });
      }
    }
    setDraft(remaining);
    setErrors(nextErrors);
    setSaving(false);
    if (restarted.length) ctx.ui.notify({ kind: "success", message: "Settings saved", detail: `Restarted ${restarted.join(", ")} to apply them.`, timeoutMs: 3000 });
    if (Object.keys(nextErrors).length) ctx.ui.notify({ kind: "warning", message: "Some settings were not saved", detail: "Fix the highlighted fields and save again." });
  };

  if (pages.length === 0) return <EmptyState icon="settings" title="No settings" description="None of the enabled plugins declares settings." />;

  return (
    <div className="flex h-full min-h-0">
      <aside className="flex w-60 shrink-0 flex-col gap-3 overflow-y-auto border-r bg-sidebar p-3" data-focus-part="sidebar">
        <SearchField aria-label="Search settings" placeholder="Search settings" value={query} onChange={setQuery} />
        <PageNav
          pages={pages}
          current={searching ? "" : (page?.id ?? "")}
          dirty={dirtyPages}
          onSelect={(id) => {
            setQuery("");
            setPageId(id);
          }}
        />
      </aside>
      <section className="flex min-w-0 flex-1 flex-col" aria-label="Settings">
        <header className="flex shrink-0 items-start justify-between gap-4 border-b px-6 py-4">
          <div className="min-w-0">
            <h1 className="m-0 truncate text-xl font-semibold tracking-tight">{searching ? "Search results" : page?.title}</h1>
            <p className="m-0 mt-0.5 truncate text-sm text-muted-foreground">
              {searching ? `${shown.length} setting${shown.length === 1 ? "" : "s"} match “${query.trim()}”` : page?.description}
            </p>
          </div>
          {!searching && page && page.id !== GENERAL_PAGE && <Badge className="mt-1 font-mono">{page.id}</Badge>}
        </header>
        <div className="min-h-0 flex-1 overflow-y-auto px-2 py-3">
          {!searching && page && page.id !== GENERAL_PAGE && authProviders(snapshot, page.id).length > 0 && (
            <div className="mx-auto mb-3 flex max-w-3xl flex-col divide-y rounded-lg border bg-card" aria-label="Accounts">
              {authProviders(snapshot, page.id).map((p) => (
                <AccountRow key={p.id} ctx={ctx} plugin={page.id} provider={p} />
              ))}
            </div>
          )}
          {shown.length === 0 ? (
            <EmptyState icon="search" title="No settings match" description={`Nothing matches “${query.trim()}”.`} />
          ) : (
            <div className="mx-auto flex max-w-3xl flex-col divide-y rounded-lg border bg-card">
              {shown.map((e) => (
                <SettingRow key={e.key} entry={e} saved={saved[e.key]} draft={draft} error={errors[e.key]} onStage={onStage} />
              ))}
            </div>
          )}
        </div>
        <footer className="flex shrink-0 items-center gap-2 border-t bg-chrome px-6 py-2.5">
          {!searching && page && (
            <Button variant="ghost" size="s" icon="reset" isDisabled={saving} onPress={() => setDraft((d) => ({ ...d, ...stageDefaults(page.entries, (k) => saved[k]) }))}>
              Reset to Defaults
            </Button>
          )}
          <span className="flex-1" />
          {dirtyKeys.length > 0 && (
            <Text size="s" tone="muted">
              {dirtyKeys.length} unsaved change{dirtyKeys.length === 1 ? "" : "s"}
            </Text>
          )}
          <Button
            size="s"
            isDisabled={dirtyKeys.length === 0 || saving}
            onPress={() => {
              setDraft({});
              setErrors({});
            }}
          >
            Revert
          </Button>
          <Button size="s" variant="primary" isDisabled={dirtyKeys.length === 0 || saving} onPress={() => void save()}>
            {saving && <Spinner size="s" className="text-primary-foreground" />}
            Save
          </Button>
        </footer>
      </section>
    </div>
  );
}
