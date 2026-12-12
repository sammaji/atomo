// A third-party frontend half: the same source an in-realm plugin would have.
// `pnpm build` bundles it into `frontend/index.js` with `@atomo/sdk` → the
// sandbox runtime and `@atomo/ui` → its remote face; the shell runs that
// bundle in a worker inside an opaque-origin frame and renders what it
// describes with real `@atomo/ui` components.

import { definePlugin, tabViewProps, useContextKey, usePluginContext, useSetting, type VfsEntry, type ViewProps } from "@atomo/sdk";
import { Banner, Button, Card, DataTable, EmptyState, Heading, Inline, PropertyList, Spinner, Stack, Text } from "@atomo/ui";
import { useEffect, useState } from "react";

const GREETING = "dev.hello-sandbox.greeting";
const TAB = "dev.hello-sandbox.tab";
const FOLDER_TAB = "dev.hello-sandbox.folder";

function Inspector() {
  const ctx = usePluginContext();
  // Context keys and settings are mirrored into the sandbox and stay current.
  const count = useContextKey("selection.count");
  const folder = useContextKey("pane.location");
  const [greeting] = useSetting<string>(GREETING, "Hello");
  const [greeted, setGreeted] = useState(0);
  return (
    <Stack gap="s" padding="s">
      <Heading level={4}>{greeting}</Heading>
      <PropertyList
        items={[
          { label: "Selected", value: String(count ?? 0) },
          { label: "Folder", value: typeof folder === "string" && folder ? decodeURIComponent(folder.replace(/^file:\/\//, "")) : "—" },
          { label: "Runs in", value: "a sandboxed worker" },
        ]}
      />
      <Inline gap="s">
        <Button
          variant="primary"
          icon="star"
          onPress={() => {
            setGreeted((n) => n + 1);
            void ctx.commands.execute("dev.hello-sandbox.greet");
          }}
        >
          Greet
        </Button>
        <Button icon="plus" onPress={() => ctx.workbench.openTab({ view: TAB })}>
          Open Tab
        </Button>
      </Inline>
      {greeted > 0 && <Text tone="muted">Greeted {greeted}×</Text>}
    </Stack>
  );
}

function clicksOf(state: unknown): number {
  const n = state && typeof state === "object" ? (state as { clicks?: unknown }).clicks : undefined;
  return typeof n === "number" ? n : 0;
}

/** A plugin tab. Its state persists with the session, so the count survives a restart. */
function HelloTab(props: ViewProps) {
  const ctx = usePluginContext();
  const tab = tabViewProps(props);
  const clicks = clicksOf(tab?.state);
  return (
    <Stack gap="m" padding="xl">
      <Heading level={2}>Hello from a tab</Heading>
      <Card title="Tab state" description="Kept with the session; only this plugin can change it.">
        <Inline gap="m">
          <Text>Clicked {clicks} times</Text>
          <Button size="s" onPress={() => tab && ctx.workbench.updateTab(tab.tabId, { state: { clicks: clicks + 1 }, title: `Hello (${clicks + 1})` })}>
            Click
          </Button>
        </Inline>
      </Card>
    </Stack>
  );
}

const formatSize = (bytes: number) => (bytes < 1024 ? `${bytes} B` : bytes < 1024 ** 2 ? `${(bytes / 1024).toFixed(1)} KB` : `${(bytes / 1024 ** 2).toFixed(1)} MB`);

/**
 * A tab opened on a resource: the folder the user was in when they ran
 * "Show This Folder in Hello Tab". The plugin may read that folder while the
 * tab is open; after a restart the tab comes back without access until the
 * user grants it again (the shell offers that above the tab).
 */
function FolderTab(props: ViewProps) {
  const ctx = usePluginContext();
  const resource = tabViewProps(props)?.resource;
  const [entries, setEntries] = useState<VfsEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!resource?.granted) return;
    let live = true;
    setError(null);
    ctx.vfs.listAll(resource.uri).then(
      (list) => live && setEntries(list),
      (e: unknown) => live && setError(e instanceof Error ? e.message : String(e)),
    );
    return () => {
      live = false;
    };
  }, [ctx, resource?.uri, resource?.granted]);
  if (!resource) return <EmptyState icon="folder" title="No folder" description="Open this tab with “Show This Folder in Hello Tab”." />;
  if (!resource.granted) return <EmptyState icon="lock" title="No access" description="Reopen the tab to let Hello Sandbox read this folder again." />;
  if (error) return <Banner tone="danger" title="Could not list the folder">{error}</Banner>;
  if (!entries) return <Spinner label="Listing" />;
  return (
    <Stack gap="s" padding="m" grow>
      <Heading level={3}>{decodeURIComponent(resource.uri.replace(/^file:\/\//, ""))}</Heading>
      <DataTable
        aria-label="Entries"
        columns={[
          { id: "name", title: "Name", sortable: true },
          { id: "kind", title: "Kind", sortable: true },
          { id: "size", title: "Size", align: "end", sortable: true },
        ]}
        rows={entries.map((e) => ({ id: e.uri, cells: { name: e.name, kind: e.kind, size: e.kind === "directory" ? "" : formatSize(e.size) } }))}
        defaultSort={{ column: "name", direction: "asc" }}
        onRowAction={(uri) => void ctx.workbench.reveal(uri)}
        empty="This folder is empty."
      />
    </Stack>
  );
}

export default definePlugin({
  activate(ctx) {
    ctx.commands.register("dev.hello-sandbox.greet", async () => {
      // Workbench read: the selection's canonical URIs (no file access implied).
      const selected = await ctx.workbench.resolveSelection();
      const greeting = ctx.settings.get<string>(GREETING) ?? "Hello";
      ctx.ui.notify({ kind: "success", message: `${greeting}!`, detail: `${selected.length} item(s) selected.` });
      return selected.length;
    });
    ctx.commands.register("dev.hello-sandbox.openTab", () => void ctx.workbench.openTab({ view: TAB }));
    // `location:read`: run from a menu, keybinding or the palette, the command
    // receives the folder the user is in and may read it while it runs; the
    // tab keeps that access for as long as it is open.
    ctx.commands.register("dev.hello-sandbox.openFolder", (_args, invocation) => {
      const folder = invocation.resources[0];
      if (!folder) return ctx.ui.notify({ kind: "warning", message: "Open a folder first." });
      ctx.workbench.openTab({ view: FOLDER_TAB, title: decodeURIComponent(folder.split("/").filter(Boolean).pop() ?? "Folder"), resource: { uri: folder, access: "read" } });
    });
    ctx.views.register("dev.hello-sandbox.inspector", Inspector);
    ctx.views.register(TAB, HelloTab);
    ctx.views.register(FOLDER_TAB, FolderTab);
  },
});
