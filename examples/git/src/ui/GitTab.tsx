// The Git tab: a toolbar, Files / Branches / Commits / Stash panels on the
// left, and the selected item's diff on the right.

import { tabViewProps, usePluginContext, type ViewProps } from "@atomo/sdk";
import {
  Badge,
  Banner,
  Button,
  Code,
  DataTable,
  DiffView,
  Disclosure,
  EmptyState,
  Inline,
  ListBox,
  PropertyList,
  ScrollView,
  Select,
  Spinner,
  Split,
  Stack,
  Switch,
  Tabs,
  Text,
  TextField,
  Toolbar,
  Tree,
  type DiffAction,
} from "@atomo/ui";
import { useEffect, useMemo, useRef, useSyncExternalStore, type ReactNode } from "react";
import type { Branch, StatusEntry } from "../git/porcelain";
import type { DiffSource } from "../git/repo";
import { entryFor, GitSession, type Panel, type Selection, type SessionState } from "../session";
import { branchDescription, basename, dirname, fileId, fileTree, folderIds, fullDate, parseFileId, relativeTime, statusCode, statusIcon, statusLabel, trackLabel } from "./format";
import { sessionFor } from "./sessions";

const HUNK_ACTIONS: Record<DiffSource, { hunk: DiffAction[]; line: DiffAction[] }> = {
  unstaged: {
    hunk: [
      { id: "stage", label: "Stage Hunk", icon: "plus" },
      { id: "discard", label: "Discard Hunk", icon: "undo" },
    ],
    line: [
      { id: "stage", label: "Stage Lines", icon: "plus" },
      { id: "discard", label: "Discard Lines", icon: "undo" },
    ],
  },
  staged: { hunk: [{ id: "unstage", label: "Unstage Hunk", icon: "minus" }], line: [{ id: "unstage", label: "Unstage Lines", icon: "minus" }] },
  untracked: { hunk: [{ id: "stage", label: "Stage Hunk", icon: "plus" }], line: [{ id: "stage", label: "Stage Lines", icon: "plus" }] },
  conflict: { hunk: [], line: [] },
};

const DIFF_MODES = [
  { id: "unified", label: "Unified" },
  { id: "split", label: "Side by Side" },
];

function useSession(session: GitSession): SessionState {
  return useSyncExternalStore(session.subscribe, session.getState);
}

export function GitTab(props: ViewProps) {
  const ctx = usePluginContext();
  const tab = tabViewProps(props);
  const resource = tab?.resource;
  const session = useMemo(() => (tab && resource?.granted ? sessionFor(ctx, tab.tabId, resource.uri) : null), [ctx, tab?.tabId, resource?.uri, resource?.granted]);

  // Refresh whenever the tab comes to the front (and when it first shows).
  const active = tab?.active ?? false;
  useEffect(() => {
    if (session && active) void session.refresh();
  }, [session, active]);

  if (!resource) return <EmptyState icon="git-branch" title="No folder" description="Open a folder, then run “Open in Git UI” from its context menu, the command palette or Extensions in the sidebar." />;
  if (!resource.uri.startsWith("file:")) return <EmptyState icon="git-branch" title="Not a local folder" description="Git works on folders on this computer." />;
  if (!resource.granted || !session) return <EmptyState icon="lock" title="No access" description="Allow access to this folder (above) to use Git here again." />;
  return <Repository session={session} tabId={tab!.tabId} />;
}

function Repository({ session, tabId }: { session: GitSession; tabId: string }) {
  const ctx = usePluginContext();
  const s = useSession(session);

  // Keep the tab title on the branch name.
  const head = s.snapshot?.status.branch.head;
  const folder = s.root ? basename(s.root) : null;
  const lastTitle = useRef<string | null>(null);
  useEffect(() => {
    if (!folder || !s.snapshot) return;
    const title = `${folder} · ${head ?? "detached"}`;
    if (title === lastTitle.current) return;
    lastTitle.current = title;
    ctx.workbench.updateTab(tabId, { title });
  }, [ctx, tabId, folder, head, s.snapshot]);

  if (s.phase === "loading") return <Spinner label="Reading the repository" />;
  if (s.phase === "failed" && s.failure) return <Failure session={session} failure={s.failure} />;
  const snap = s.snapshot!;
  const branch = snap.status.branch;
  const busy = s.busy !== null;

  return (
    <Stack grow>
      <Toolbar aria-label="Git">
        <Inline gap="s" padding="s" grow>
          <Badge tone={branch.head ? "accent" : "warning"}>{branch.head ?? `detached at ${branch.oid?.slice(0, 7) ?? "?"}`}</Badge>
          {branch.upstream && <Text size="s" tone="muted">{`${branch.upstream} ${trackLabel(branch)}`.trim()}</Text>}
          {s.busy && <Spinner size="s" label={`${s.busy}…`} />}
        </Inline>
        <Inline gap="xs" padding="s">
          <Button size="s" variant="ghost" icon="refresh" aria-label="Refresh (R)" isDisabled={busy} onPress={() => void session.refresh()} />
          <Button size="s" variant="ghost" icon="cloud" isDisabled={busy} onPress={() => void session.fetch()}>
            Fetch
          </Button>
          <Button size="s" variant="ghost" icon="download" isDisabled={busy || !branch.head} onPress={() => void session.pull()}>
            Pull
          </Button>
          <Button size="s" variant="ghost" icon="upload" isDisabled={busy || !branch.head || !branch.oid} onPress={() => void session.push()}>
            Push
          </Button>
          <Button size="s" variant="ghost" icon="git-branch" isDisabled={busy || !branch.oid} onPress={() => void session.createBranch()}>
            New Branch
          </Button>
          <Button size="s" variant="ghost" icon="archive" isDisabled={busy || snap.status.entries.length === 0} onPress={() => void session.stashPush()}>
            Stash
          </Button>
        </Inline>
      </Toolbar>
      {s.notice && (
        <Banner tone={s.notice.tone} title={s.notice.title} onDismiss={() => session.dismissNotice()}>
          {s.notice.detail}
        </Banner>
      )}
      {snap.merging && (
        <Banner
          tone="warning"
          title="Merge in progress"
          actions={
            <Button size="s" variant="danger" isDisabled={busy} onPress={() => void session.abortMerge()}>
              Abort Merge
            </Button>
          }
        >
          {s.groups.conflicts.length ? `Resolve ${s.groups.conflicts.length} conflicted file(s), then commit.` : "All conflicts are resolved: commit to finish the merge."}
        </Banner>
      )}
      {!branch.head && branch.oid && !snap.merging && (
        <Banner
          tone="info"
          title="HEAD is detached"
          actions={
            <Button size="s" isDisabled={busy} onPress={() => void session.createBranch()}>
              Create Branch Here
            </Button>
          }
        >
          New commits won't belong to a branch until you create one.
        </Banner>
      )}
      <Split defaultSize={360} minSize={240} maxSize={720} separatorLabel="Resize panels">
        <Stack grow>
          <Tabs
            aria-label="Repository"
            selectedKey={s.panel}
            onSelectionChange={(id) => session.setPanel(id as Panel)}
            items={[
              { id: "files", title: `Files${countLabel(snap.status.entries.filter((e) => e.kind !== "ignored").length)}`, icon: "document", content: <FilesPanel session={session} s={s} /> },
              { id: "branches", title: "Branches", icon: "git-branch", content: <BranchesPanel session={session} s={s} /> },
              { id: "commits", title: "Commits", icon: "git-commit", content: <CommitsPanel session={session} s={s} /> },
              { id: "stash", title: `Stash${countLabel(snap.stashes.length)}`, icon: "archive", content: <StashPanel session={session} s={s} /> },
            ]}
          />
          {s.panel === "files" && <CommitBox session={session} s={s} />}
        </Stack>
        <Stack grow>
          <DetailPane session={session} s={s} />
        </Stack>
      </Split>
    </Stack>
  );
}

const countLabel = (n: number) => (n ? ` (${n})` : "");

function Failure({ session, failure }: { session: GitSession; failure: NonNullable<SessionState["failure"]> }) {
  const retry = (
    <Button icon="refresh" onPress={() => void session.refresh()}>
      Try Again
    </Button>
  );
  switch (failure.kind) {
    case "notRepository":
      return <EmptyState icon="git-branch" title="Not a git repository" description="This folder is not inside a git repository. Run “Open in Git UI” on a folder that is." actions={retry} />;
    case "gitMissing":
      return <EmptyState icon="terminal" title="Git is not installed" description="Install git (on macOS: xcode-select --install) and try again." actions={retry} />;
    default:
      return <EmptyState icon="error" title="Could not read the repository" description={failure.message} actions={retry} />;
  }
}

// ---------------------------------------------------------------------------
// Files

function FilesPanel({ session, s }: { session: GitSession; s: SessionState }) {
  const { conflicts, staged, unstaged, untracked } = s.groups;
  const busy = s.busy !== null;
  if (!conflicts.length && !staged.length && !unstaged.length && !untracked.length) {
    return <EmptyState icon="success" title="Nothing to commit" description="The working tree is clean." />;
  }
  return (
    <Stack gap="xs" padding="xs">
      <Inline justify="end">
        <Switch isSelected={s.fileTree} onChange={(v) => session.setFileTree(v)}>
          Folders
        </Switch>
      </Inline>
      {conflicts.length > 0 && <FileSection session={session} s={s} title="Conflicts" source="conflict" entries={conflicts} />}
      {staged.length > 0 && (
        <FileSection
          session={session}
          s={s}
          title="Staged Changes"
          source="staged"
          entries={staged}
          actions={
            <Button size="s" variant="ghost" icon="minus" isDisabled={busy} onPress={() => void session.unstageAll()}>
              Unstage All
            </Button>
          }
        />
      )}
      {unstaged.length > 0 && (
        <FileSection
          session={session}
          s={s}
          title="Changes"
          source="unstaged"
          entries={unstaged}
          actions={
            <Button size="s" variant="ghost" icon="plus" isDisabled={busy} onPress={() => void session.stageAll()}>
              Stage All
            </Button>
          }
        />
      )}
      {untracked.length > 0 && <FileSection session={session} s={s} title="Untracked" source="untracked" entries={untracked} />}
    </Stack>
  );
}

function FileSection({ session, s, title, source, entries, actions }: { session: GitSession; s: SessionState; title: string; source: DiffSource; entries: StatusEntry[]; actions?: ReactNode }) {
  const sel = s.selection?.type === "file" && s.selection.source === source ? s.selection.path : null;
  const select = (path: string) => void session.select({ type: "file", source, path });
  const toggle = (path: string) => {
    const entry = entries.find((e) => e.path === path);
    if (!entry || source === "conflict") return;
    void (source === "staged" ? session.unstage(entry) : session.stage(entry));
  };
  const list = s.fileTree ? (
    <FileTreeList source={source} entries={entries} selected={sel} onSelect={select} />
  ) : (
    <ListBox
      aria-label={title}
      selectionMode="single"
      selectedKeys={sel ? [sel] : []}
      onSelectionChange={(keys) => {
        const [path] = [...keys];
        if (path !== undefined) select(path);
      }}
      onAction={toggle}
      items={entries.map((e) => ({
        id: e.path,
        label: basename(e.path),
        description: [dirname(e.path), e.origPath ? `from ${e.origPath}` : ""].filter(Boolean).join(" · ") || undefined,
        icon: statusIcon(e, source),
        trailing: source === "conflict" ? "!" : statusCode(e, source),
      }))}
    />
  );
  return (
    <Disclosure variant="section" title={`${title} (${entries.length})`} actions={actions}>
      {list}
    </Disclosure>
  );
}

function FileTreeList({ source, entries, selected, onSelect }: { source: DiffSource; entries: StatusEntry[]; selected: string | null; onSelect(path: string): void }) {
  const items = useMemo(() => fileTree(entries, source), [entries, source]);
  const expanded = useMemo(() => folderIds(items), [items]);
  return (
    <Tree
      aria-label="Files"
      items={items}
      defaultExpandedKeys={expanded}
      selectedKey={selected === null ? null : fileId(source, selected)}
      onAction={(id) => {
        const f = parseFileId(id);
        if (f) onSelect(f.path);
      }}
    />
  );
}

function CommitBox({ session, s }: { session: GitSession; s: SessionState }) {
  const { summary, body, amend } = s.message;
  const staged = s.groups.staged.length;
  const canCommit = !s.busy && summary.trim().length > 0 && (staged > 0 || amend) && s.groups.conflicts.length === 0;
  return (
    <Stack gap="s" padding="s">
      <TextField aria-label="Commit summary" placeholder={amend ? "Amended summary" : "Summary (⌘Enter to commit)"} value={summary} onChange={(v) => session.setMessage({ summary: v })} />
      <TextField aria-label="Commit description" placeholder="Description (optional)" value={body} onChange={(v) => session.setMessage({ body: v })} />
      <Inline justify="between">
        <Switch isSelected={amend} isDisabled={!s.snapshot?.status.branch.oid} onChange={(v) => void session.setAmend(v)}>
          Amend last commit
        </Switch>
        <Button variant="primary" size="s" icon="check" isDisabled={!canCommit} onPress={() => void session.commit()}>
          {amend ? "Amend" : staged ? `Commit ${staged} file${staged === 1 ? "" : "s"}` : "Commit"}
        </Button>
      </Inline>
    </Stack>
  );
}

// ---------------------------------------------------------------------------
// Branches, commits, stashes

function BranchesPanel({ session, s }: { session: GitSession; s: SessionState }) {
  const branches = s.snapshot?.branches ?? [];
  const local = branches.filter((b) => !b.remote);
  const remote = branches.filter((b) => b.remote);
  const sel = s.selection?.type === "branch" ? s.selection.ref : null;
  const items = (list: Branch[]) =>
    list.map((b) => ({ id: b.ref, label: b.name, description: branchDescription(b) || undefined, icon: b.current ? "check" : "git-branch", trailing: trackLabel(b) || undefined }));
  const onSelect = (keys: Set<string>) => {
    const [ref] = [...keys];
    if (ref) void session.select({ type: "branch", ref });
  };
  if (!branches.length) return <EmptyState icon="git-branch" title="No branches yet" description="Make the first commit to create one." />;
  return (
    <Stack gap="xs" padding="xs">
      <Disclosure variant="section" title={`Local (${local.length})`}>
        <ListBox aria-label="Local branches" selectionMode="single" selectedKeys={sel ? [sel] : []} onSelectionChange={onSelect} onAction={(ref) => void session.checkout(ref)} items={items(local)} />
      </Disclosure>
      {remote.length > 0 && (
        <Disclosure variant="section" title={`Remote (${remote.length})`} defaultExpanded={false}>
          <ListBox aria-label="Remote branches" selectionMode="single" selectedKeys={sel ? [sel] : []} onSelectionChange={onSelect} onAction={(ref) => void session.checkout(ref)} items={items(remote)} />
        </Disclosure>
      )}
      <Text size="xs" tone="muted">
        Double-click or press Enter to switch branches.
      </Text>
    </Stack>
  );
}

function CommitsPanel({ session, s }: { session: GitSession; s: SessionState }) {
  const sel = s.selection?.type === "commit" ? s.selection.hash : null;
  const rows = useMemo(
    () =>
      s.commits.map((c, i) => ({
        id: c.hash,
        cells: {
          graph: s.graph[i] ?? "",
          subject: c.refs.length ? `${c.subject}  [${c.refs.join(", ")}]` : c.subject,
          author: c.author,
          date: relativeTime(c.time),
          hash: c.shortHash,
        },
      })),
    [s.commits, s.graph],
  );
  if (!s.commits.length) return <EmptyState icon="git-commit" title="No commits yet" description="Stage files and commit to start the history." />;
  return (
    <Stack gap="xs" padding="xs">
      <DataTable
        aria-label="Commits"
        columns={[
          { id: "graph", title: "" },
          { id: "subject", title: "Message" },
          { id: "author", title: "Author" },
          { id: "date", title: "Date" },
          { id: "hash", title: "Commit" },
        ]}
        rows={rows}
        selectionMode="single"
        selectedKeys={sel ? [sel] : []}
        onSelectionChange={(keys) => {
          const [hash] = [...keys];
          if (hash) void session.select({ type: "commit", hash });
        }}
      />
      {s.hasMoreCommits && (
        <Inline justify="center" padding="s">
          <Button size="s" variant="secondary" onPress={() => void session.loadMoreCommits()}>
            Load More
          </Button>
        </Inline>
      )}
    </Stack>
  );
}

function StashPanel({ session, s }: { session: GitSession; s: SessionState }) {
  const stashes = s.snapshot?.stashes ?? [];
  const sel = s.selection?.type === "stash" ? s.selection.ref : null;
  return (
    <Stack gap="s" padding="xs">
      <Inline justify="end">
        <Button size="s" variant="secondary" icon="archive" isDisabled={s.busy !== null || !s.snapshot?.status.entries.length} onPress={() => void session.stashPush()}>
          Stash Changes
        </Button>
      </Inline>
      {stashes.length === 0 ? (
        <EmptyState icon="archive" title="No stashes" description="Stash your changes to set them aside and get a clean working tree." />
      ) : (
        <ListBox
          aria-label="Stashes"
          selectionMode="single"
          selectedKeys={sel ? [sel] : []}
          onSelectionChange={(keys) => {
            const [ref] = [...keys];
            if (ref) void session.select({ type: "stash", ref });
          }}
          onAction={(ref) => void session.stashApply(ref)}
          items={stashes.map((st) => ({ id: st.ref, label: st.message, description: `${st.ref} · ${relativeTime(st.time)}`, icon: "archive" }))}
        />
      )}
    </Stack>
  );
}

// ---------------------------------------------------------------------------
// The right side: what the selection shows, its actions and its diff

function DetailPane({ session, s }: { session: GitSession; s: SessionState }) {
  const sel = s.selection;
  if (!sel) return <EmptyState icon="diff" title="Nothing selected" description="Select a file to see its changes, or a commit, branch or stash to see what it contains." />;
  return (
    <Stack grow>
      <Inline gap="s" padding="s" justify="between" wrap>
        <SelectionHeader session={session} s={s} sel={sel} />
        <Select aria-label="Diff layout" items={DIFF_MODES} selectedKey={s.diffMode} onSelectionChange={(id) => session.setDiffMode(id === "split" ? "split" : "unified")} />
      </Inline>
      <ScrollView axis="y">
        <Stack gap="s" padding="s">
          {s.diff?.details && <CommitDetailsView s={s} />}
          <DiffBody session={session} s={s} sel={sel} />
        </Stack>
      </ScrollView>
    </Stack>
  );
}

function SelectionHeader({ session, s, sel }: { session: GitSession; s: SessionState; sel: Selection }) {
  const busy = s.busy !== null;
  switch (sel.type) {
    case "file": {
      const entry = entryFor(s.groups, sel);
      if (!entry) return <Text tone="muted">{sel.path}</Text>;
      return (
        <Inline gap="s" wrap>
          <Text weight="semibold" truncate title={sel.path}>
            {sel.path}
          </Text>
          <Badge tone={sel.source === "conflict" ? "danger" : sel.source === "staged" ? "success" : "neutral"}>{statusLabel(entry, sel.source)}</Badge>
          <FileActions session={session} entry={entry} source={sel.source} busy={busy} />
        </Inline>
      );
    }
    case "commit":
      return (
        <Inline gap="s" wrap>
          <Text weight="semibold">Commit</Text>
          <Button size="s" variant="ghost" icon="git-branch" isDisabled={busy} onPress={() => void session.createBranch(sel.hash)}>
            New Branch Here
          </Button>
          <Button size="s" variant="ghost" icon="git-commit" isDisabled={busy} onPress={() => void session.checkoutCommit(sel.hash)}>
            Check Out
          </Button>
        </Inline>
      );
    case "branch": {
      const b = s.snapshot?.branches.find((x) => x.ref === sel.ref);
      if (!b) return <Text tone="muted">Branch</Text>;
      return (
        <Inline gap="s" wrap>
          <Text weight="semibold">{b.name}</Text>
          {b.current && <Badge tone="accent">current</Badge>}
          <Button size="s" variant="ghost" icon="check" isDisabled={busy || b.current} onPress={() => void session.checkout(b.ref)}>
            Switch To
          </Button>
          <Button size="s" variant="ghost" icon="git-branch" isDisabled={busy} onPress={() => void session.createBranch(b.name)}>
            New Branch From
          </Button>
          {!b.remote && (
            <Button size="s" variant="ghost" icon="trash" isDisabled={busy || b.current} onPress={() => void session.deleteBranch(b.ref)}>
              Delete
            </Button>
          )}
        </Inline>
      );
    }
    case "stash":
      return (
        <Inline gap="s" wrap>
          <Text weight="semibold">{sel.ref}</Text>
          <Button size="s" variant="ghost" icon="check" isDisabled={busy} onPress={() => void session.stashApply(sel.ref)}>
            Apply
          </Button>
          <Button size="s" variant="ghost" icon="upload" isDisabled={busy} onPress={() => void session.stashPop(sel.ref)}>
            Pop
          </Button>
          <Button size="s" variant="ghost" icon="trash" isDisabled={busy} onPress={() => void session.stashDrop(sel.ref)}>
            Drop
          </Button>
        </Inline>
      );
  }
}

function FileActions({ session, entry, source, busy }: { session: GitSession; entry: StatusEntry; source: DiffSource; busy: boolean }) {
  switch (source) {
    case "conflict":
      return (
        <Inline gap="xs" wrap>
          <Button size="s" variant="ghost" isDisabled={busy} onPress={() => void session.resolve(entry, "ours")}>
            Use Ours
          </Button>
          <Button size="s" variant="ghost" isDisabled={busy} onPress={() => void session.resolve(entry, "theirs")}>
            Use Theirs
          </Button>
          <Button size="s" variant="secondary" icon="check" isDisabled={busy} onPress={() => void session.resolve(entry, "marked")}>
            Mark Resolved
          </Button>
        </Inline>
      );
    case "staged":
      return (
        <Button size="s" variant="secondary" icon="minus" isDisabled={busy} onPress={() => void session.unstage(entry)}>
          Unstage
        </Button>
      );
    default:
      return (
        <Inline gap="xs" wrap>
          <Button size="s" variant="secondary" icon="plus" isDisabled={busy} onPress={() => void session.stage(entry)}>
            Stage
          </Button>
          <Button size="s" variant="ghost" icon={source === "untracked" ? "trash" : "undo"} isDisabled={busy} onPress={() => void session.discard(entry, source)}>
            {source === "untracked" ? "Delete" : "Discard"}
          </Button>
        </Inline>
      );
  }
}

function CommitDetailsView({ s }: { s: SessionState }) {
  const d = s.diff!.details!;
  return (
    <Stack gap="s">
      <PropertyList
        items={[
          { label: "Commit", value: d.hash },
          { label: "Author", value: `${d.author} <${d.email}>` },
          { label: "Date", value: fullDate(d.authorTime) },
          ...(d.committer !== d.author ? [{ label: "Committer", value: `${d.committer}, ${fullDate(d.committerTime)}` }] : []),
          ...(d.parents.length ? [{ label: d.parents.length > 1 ? "Parents" : "Parent", value: d.parents.map((p) => p.slice(0, 10)).join(", ") }] : []),
        ]}
      />
      <Code block>{d.message}</Code>
    </Stack>
  );
}

function DiffBody({ session, s, sel }: { session: GitSession; s: SessionState; sel: Selection }) {
  if (s.diffError) return <Banner tone="danger" title="Could not show the diff">{s.diffError}</Banner>;
  if (!s.diff) return s.diffLoading ? <Spinner label="Loading diff" /> : null;
  const { shown, capped } = s.diff;
  const actions = sel.type === "file" && !s.busy ? HUNK_ACTIONS[sel.source] : null;
  return (
    <Stack gap="s">
      {capped && (
        <Banner tone="warning" title="Diff too large">
          Git's output was cut at 16 MiB.
        </Banner>
      )}
      <DiffView
        aria-label="Changes"
        diff={shown.text}
        mode={s.diffMode}
        maxLines={shown.shownLines + 100}
        emptyText={sel.type === "file" ? "No textual changes (mode change or empty file)." : "No changes."}
        hunkActions={actions?.hunk}
        lineActions={actions?.line}
        onHunkAction={(e) => void session.diffAction({ action: e.action, hunk: e.hunk })}
        onLineAction={(e) => void session.diffAction({ action: e.action, hunk: e.hunk, lines: e.lines })}
      />
      {shown.truncated && (
        <Banner
          tone="info"
          title={`Showing ${shown.shownLines.toLocaleString("en")} of ${shown.totalLines.toLocaleString("en")} lines`}
          actions={
            <Button size="s" onPress={() => session.showMore()}>
              Show More
            </Button>
          }
        >
          Large diffs are shown in parts.
        </Banner>
      )}
    </Stack>
  );
}
