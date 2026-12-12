// The editor tab: Markdown source and a live preview of one file, opened on
// that file as the tab's resource. The tab may read and write the file only
// while it holds the grant the user gave by running "Open in Markdown Editor".

import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";
import { basename, tabViewProps, usePluginContext, type PluginContext, type TabViewData, type ViewProps } from "@atomo/sdk";
import { Badge, Banner, Button, CodeEditor, Divider, EmptyState, Inline, Markdown, Spinner, Split, Stack, Text, Toolbar, type EditorEdit, type IconName } from "@atomo/ui";
import { formatChange, type FormatKind, type Selection } from "./format";
import { classifyLink, type LinkTarget } from "./links";
import { readSettings, tabStateOf, type EditorSettings, type TabState, type ViewMode } from "./settings";
import { draftKey, draftOf, initialDoc, isDirty, isDraft, reduce, reload, resolveConflict, save, tabTitle, type ConflictChoice, type Doc, type DocIo, type DocState } from "./session";
import { formatStats, textStats } from "./stats";

const MODES: ReadonlyArray<{ id: ViewMode; label: string; icon: IconName }> = [
  { id: "edit", label: "Edit", icon: "pencil" },
  { id: "split", label: "Split", icon: "split" },
  { id: "preview", label: "Preview", icon: "eye" },
];

const FORMATS: ReadonlyArray<{ kind: FormatKind; label: string; icon: IconName }> = [
  { kind: "bold", label: "Bold", icon: "bold" },
  { kind: "italic", label: "Italic", icon: "italic" },
  { kind: "heading", label: "Heading", icon: "heading" },
  { kind: "link", label: "Link", icon: "link" },
  { kind: "list", label: "Bulleted list", icon: "list" },
  { kind: "code", label: "Code", icon: "code" },
  { kind: "quote", label: "Quote", icon: "quote" },
];

const CONFLICT_CHOICES: ReadonlyArray<{ id: ConflictChoice; label: string; description: string }> = [
  { id: "reload", label: "Reload from Disk", description: "Discard your edits and show the file as it is now" },
  { id: "overwrite", label: "Overwrite", description: "Replace the file on disk with your version" },
  { id: "keep", label: "Keep Editing", description: "Decide later; saving asks again" },
];

/** Drafts are kept in the plugin's storage; huge documents are not worth the copy. */
const MAX_DRAFT = 2 * 1024 * 1024;
/** A formatting edit the editor has not reported back yet blocks the next one this long. */
const EDIT_ROUND_TRIP_MS = 500;
const DEFAULT_PREVIEW_WIDTH = 480;

const messageOf = (e: unknown) => (e instanceof Error ? e.message : String(e));
const codeOf = (e: unknown) => (e && typeof e === "object" && "code" in e ? String((e as { code: unknown }).code) : undefined);

export function EditorTab(props: ViewProps) {
  const tab = tabViewProps(props);
  const resource = tab?.resource;
  if (!tab || !resource) {
    return <EmptyState icon="document" title="No file" description="Right-click a Markdown file and choose Open in Markdown Editor." />;
  }
  if (!resource.granted) return <NoAccess uri={resource.uri} />;
  return <DocumentEditor key={resource.uri} tab={tab} uri={resource.uri} writable={resource.access === "write"} />;
}

/** Saving settings reloads the plugin, so reading them once per editor is enough. */
function useEditorSettings(ctx: PluginContext): EditorSettings {
  return useMemo(() => readSettings((key) => ctx.settings.get(key)), [ctx]);
}

/** The document state in a ref as well, so async save steps always see the latest. */
function useDoc(): [DocState, Doc] {
  const ref = useRef<DocState>(initialDoc);
  const [, rerender] = useReducer((n: number) => n + 1, 0);
  const doc = useMemo<Doc>(
    () => ({
      get: () => ref.current,
      dispatch: (e) => {
        ref.current = reduce(ref.current, e);
        rerender();
      },
    }),
    [],
  );
  return [ref.current, doc];
}

function useDocIo(ctx: PluginContext, uri: string, name: string): DocIo {
  return useMemo<DocIo>(
    () => ({
      read: async () => {
        const file = await ctx.vfs.readText(uri);
        return { text: file.text, version: file.version };
      },
      write: (text, expectVersion) => ctx.vfs.write(uri, text, expectVersion ? { expectVersion } : {}),
      currentVersion: async () => {
        try {
          return (await ctx.vfs.stat(uri)).version;
        } catch (e) {
          if (codeOf(e) === "not_found") return undefined;
          throw e;
        }
      },
      chooseOnConflict: async () => {
        const picked = await ctx.ui.quickPick(CONFLICT_CHOICES, { title: `${name} changed on disk`, placeholder: "Your edits and the file on disk differ" });
        return picked?.id ?? "keep";
      },
      reportError: (message) => ctx.ui.notify({ kind: "error", message: `Markdown Editor: ${name}`, detail: message }),
    }),
    [ctx, uri, name],
  );
}

function DocumentEditor({ tab, uri, writable }: { tab: TabViewData; uri: string; writable: boolean }) {
  const ctx = usePluginContext();
  const settings = useEditorSettings(ctx);
  const name = basename(uri) || uri;
  const [s, doc] = useDoc();
  const io = useDocIo(ctx, uri, name);
  const dirty = isDirty(s);

  const tabState = tabStateOf(tab.state);
  const latestTabState = useRef(tabState);
  latestTabState.current = tabState;
  const mode = tabState.mode ?? settings.defaultView;
  const updateState = useCallback((patch: Partial<TabState>) => ctx.workbench.updateTab(tab.tabId, { state: { ...latestTabState.current, ...patch } }), [ctx, tab.tabId]);
  // Dragging the divider reports every pixel; the session only needs where it ends up.
  const sizeTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const onPreviewResize = (px: number) => {
    clearTimeout(sizeTimer.current);
    sizeTimer.current = setTimeout(() => {
      if (px !== latestTabState.current.previewSize) updateState({ previewSize: px });
    }, 400);
  };
  useEffect(() => () => clearTimeout(sizeTimer.current), []);

  // Load the file, together with unsaved changes kept from an earlier session.
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let live = true;
    Promise.all([ctx.vfs.readText(uri), ctx.storage.get<unknown>(draftKey(uri)).catch(() => undefined)]).then(
      ([file, draft]) => live && doc.dispatch({ type: "loaded", text: file.text, version: file.version, draft: isDraft(draft) ? draft : null }),
      (e: unknown) => live && doc.dispatch({ type: "loadFailed", message: messageOf(e) }),
    );
    return () => {
      live = false;
    };
  }, [ctx, uri, doc, attempt]);

  useEffect(() => {
    ctx.workbench.updateTab(tab.tabId, { title: tabTitle(name, dirty) });
  }, [ctx, tab.tabId, name, dirty]);

  // There is no way to stop a tab from closing, so unsaved text is kept in
  // storage (shortly after each change and when the tab goes away) and
  // offered again when the file is reopened.
  const persisted = useRef<string | null | undefined>(undefined);
  const persistDraft = useCallback(() => {
    const st = doc.get();
    // An offered draft stays until the user decides about it.
    if (st.phase !== "ready" || st.draftOffer) return;
    const draft = draftOf(st, Date.now());
    if (draft && draft.text.length > MAX_DRAFT) return;
    const key = draft?.text ?? null;
    if (key === persisted.current) return;
    persisted.current = key;
    void ctx.storage.set(draftKey(uri), draft ?? undefined).catch(() => {});
  }, [ctx, uri, doc]);
  useEffect(() => {
    const t = setTimeout(persistDraft, 800);
    return () => clearTimeout(t);
  }, [s.text, s.base, s.draftOffer, persistDraft]);
  useEffect(() => persistDraft, [persistDraft]);

  const saveNow = useCallback(() => {
    if (writable) void save(io, doc);
  }, [io, doc, writable]);

  useEffect(() => {
    if (!settings.autosave || !writable || !dirty || s.conflict || s.saving || s.draftOffer) return;
    const t = setTimeout(() => void save(io, doc, { interactive: false }), settings.autosaveDelay * 1000);
    return () => clearTimeout(t);
  }, [settings.autosave, settings.autosaveDelay, writable, dirty, s.text, s.conflict, s.saving, s.draftOffer, io, doc]);

  // Formatting: the editor reports its selection; a button turns it into an
  // edit the editor applies itself.
  const selection = useRef<Selection>({ anchor: 0, head: 0 });
  const [edit, setEdit] = useState<EditorEdit | undefined>(undefined);
  const editSeq = useRef(0);
  const pendingEdit = useRef(0);
  const applyFormat = (kind: FormatKind) => {
    const st = doc.get();
    if (st.phase !== "ready" || !writable || Date.now() - pendingEdit.current < EDIT_ROUND_TRIP_MS) return;
    pendingEdit.current = Date.now();
    setEdit({ id: ++editSeq.current, ...formatChange(st.text, selection.current, kind) });
  };
  const onChange = (text: string) => {
    pendingEdit.current = 0;
    doc.dispatch({ type: "edited", text });
  };

  const onLinkClick = (href: string) => void followLink(ctx, classifyLink(href, uri));
  const stats = useMemo(() => formatStats(textStats(s.text)), [s.text]);

  if (s.phase === "loading") {
    return (
      <Stack grow align="center">
        <Spinner label={`Opening ${name}`} />
      </Stack>
    );
  }
  if (s.phase === "failed") {
    return (
      <EmptyState
        icon="error"
        title={`Couldn't open ${name}`}
        description={s.error}
        actions={
          <Button icon="refresh" onPress={() => setAttempt((n) => n + 1)}>
            Try Again
          </Button>
        }
      />
    );
  }

  const editor = (
    <CodeEditor
      value={s.text}
      revision={s.revision}
      language="markdown"
      lineNumbers={settings.lineNumbers}
      wrap={settings.wrap}
      readOnly={!writable}
      edit={edit}
      onChange={onChange}
      onSelectionChange={(sel) => (selection.current = sel)}
      onSave={(text) => {
        doc.dispatch({ type: "edited", text });
        saveNow();
      }}
      aria-label={`${name} source`}
    />
  );
  // A collapsed preview would still re-render the whole document on every change.
  const preview = <Markdown source={mode === "edit" ? "" : s.text} onLinkClick={onLinkClick} aria-label={`${name} preview`} />;

  return (
    <Stack grow gap="none">
      <Inline padding="s" gap="m" justify="between" wrap>
        <Inline gap="m">
          <Toolbar aria-label="View">
            {MODES.map((m) => (
              <Button key={m.id} size="s" variant={m.id === mode ? "secondary" : "ghost"} icon={m.icon} aria-label={`${m.label} view`} onPress={() => updateState({ mode: m.id })}>
                {m.label}
              </Button>
            ))}
          </Toolbar>
          {mode !== "preview" && writable && (
            <Toolbar aria-label="Formatting">
              {FORMATS.map((f) => (
                <Button key={f.kind} size="s" variant="ghost" icon={f.icon} aria-label={f.label} onPress={() => applyFormat(f.kind)} />
              ))}
            </Toolbar>
          )}
        </Inline>
        <Inline gap="s">
          <Text size="xs" tone="muted">
            {stats}
          </Text>
          {s.saving ? <Badge tone="info">Saving…</Badge> : s.conflict ? <Badge tone="danger">Changed on disk</Badge> : dirty ? <Badge tone="warning">Unsaved</Badge> : null}
          {writable && (
            <Button size="s" variant="primary" icon="save" isDisabled={s.saving || (!dirty && !s.conflict)} onPress={saveNow}>
              Save
            </Button>
          )}
        </Inline>
      </Inline>
      <Divider />
      <Banners state={s} name={name} writable={writable} doc={doc} io={io} />
      {mode === "preview" ? (
        preview
      ) : (
        <Split
          primary="end"
          primaryHidden={mode === "edit"}
          defaultSize={tabState.previewSize ?? DEFAULT_PREVIEW_WIDTH}
          minSize={200}
          maxSize={4000}
          separatorLabel="Resize preview"
          onSizeChange={onPreviewResize}
        >
          {[editor, preview]}
        </Split>
      )}
    </Stack>
  );
}

function Banners({ state: s, name, writable, doc, io }: { state: DocState; name: string; writable: boolean; doc: Doc; io: DocIo }) {
  const [restoredSeen, setRestoredSeen] = useState(false);
  return (
    <>
      {!writable && (
        <Banner tone="info" title="Read-only">
          This tab was opened without permission to change {name}.
        </Banner>
      )}
      {s.conflict && (
        <Banner
          tone="warning"
          title={`${name} changed on disk`}
          actions={
            <Inline gap="s">
              <Button size="s" onPress={() => void reload(io, doc)}>
                Reload from Disk
              </Button>
              <Button size="s" variant="danger" onPress={() => void resolveConflict({ ...io, chooseOnConflict: async () => "overwrite" }, doc)}>
                Overwrite
              </Button>
            </Inline>
          }
        >
          Someone else changed the file after you opened it. Reload to see their version (your edits are discarded), or overwrite it with yours.
        </Banner>
      )}
      {s.draftOffer && (
        <Banner
          tone="info"
          title="Unsaved changes from an earlier session"
          actions={
            <Inline gap="s">
              <Button size="s" variant="primary" onPress={() => doc.dispatch({ type: "restoreDraft" })}>
                Restore
              </Button>
              <Button size="s" onPress={() => doc.dispatch({ type: "discardDraft" })}>
                Discard
              </Button>
            </Inline>
          }
        >
          {`The file changed on disk after these edits were made (${new Date(s.draftOffer.savedAt).toLocaleString()}). Restoring replaces the text in the editor; nothing is saved until you save.`}
        </Banner>
      )}
      {s.restored && !restoredSeen && (
        <Banner
          tone="info"
          title="Restored unsaved changes"
          onDismiss={() => setRestoredSeen(true)}
          actions={
            <Button size="s" onPress={() => doc.dispatch({ type: "discardDraft" })}>
              Discard Them
            </Button>
          }
        >
          This tab was closed with unsaved edits; they are back in the editor.
        </Banner>
      )}
    </>
  );
}

async function followLink(ctx: PluginContext, target: LinkTarget): Promise<void> {
  try {
    switch (target.kind) {
      case "web":
        // A sandboxed plugin can neither open a browser nor write the clipboard: hand the address to the user.
        await ctx.ui.prompt({ title: "Open Web Link", message: "Copy the address and open it in your browser.", value: target.url });
        return;
      case "heading":
        ctx.ui.notify({ kind: "info", message: "The preview can't jump to headings", detail: `#${target.fragment}` });
        return;
      case "markdown":
        // This tab can only touch its own file: show the other one where the user can open it.
        await ctx.workbench.reveal(target.uri);
        ctx.ui.notify({ kind: "info", message: `Showing ${target.name}`, detail: "Right-click it and choose Open in Markdown Editor to edit it." });
        return;
      case "file":
        if (target.folder) await ctx.workbench.navigate(target.uri, { newTab: true });
        else await ctx.workbench.reveal(target.uri);
        return;
      case "unsupported":
        ctx.ui.notify({ kind: "warning", message: "This link can't be opened from here", detail: target.href });
        return;
    }
  } catch (e) {
    ctx.ui.notify({ kind: "error", message: "Couldn't follow the link", detail: messageOf(e) });
  }
}

/**
 * A tab restored with the session has no access to its file until the user
 * grants it again (the shell's bar above the tab does that). Show what we
 * still can: the file if it happens to be readable anyway, else the unsaved
 * draft kept from the last session.
 */
function NoAccess({ uri }: { uri: string }) {
  const ctx = usePluginContext();
  const name = basename(uri) || uri;
  const [shown, setShown] = useState<{ text: string; draft: boolean } | null>(null);
  useEffect(() => {
    let live = true;
    ctx.vfs.readText(uri).then(
      (file) => live && setShown({ text: file.text, draft: false }),
      () =>
        ctx.storage.get<unknown>(draftKey(uri)).then(
          (d) => live && setShown(isDraft(d) ? { text: d.text, draft: true } : null),
          () => {},
        ),
    );
    return () => {
      live = false;
    };
  }, [ctx, uri]);
  return (
    <Stack grow gap="none">
      <EmptyState
        icon="lock"
        title="Reopen to edit"
        description={`Markdown Editor can't open ${name} since this tab was restored. Choose Allow Editing above, or open the file again from its folder.`}
        actions={
          <Button icon="folder-open" onPress={() => void ctx.workbench.reveal(uri).catch(() => {})}>
            Show in Folder
          </Button>
        }
      />
      {shown && (
        <>
          <Divider />
          {shown.draft && <Banner tone="info" title="Unsaved changes from your last session">They come back in the editor once you allow editing. Read-only preview:</Banner>}
          <Markdown source={shown.text} aria-label={`${name} preview`} />
        </>
      )}
    </Stack>
  );
}
