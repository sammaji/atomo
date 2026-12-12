// The Graphite tab: a toolbar, the stacks and working-tree changes on the
// left, and the selected branch (its PR, commits and diff) or file on the right.

import { tabViewProps, usePluginContext, type PluginContext, type ViewProps } from "@atomo/sdk";
import { Badge, Banner, Button, DataTable, Disclosure, DiffView, EmptyState, Inline, ListBox, Markdown, PropertyList, ScrollView, Spinner, Split, Stack, Switch, Text, TextField, Toolbar, Tree } from "@atomo/ui";
import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import type { Change } from "../gt/parse";
import type { StackNode } from "../gt/stack";
import { changeFor, GraphiteSession, type SessionState } from "../session";
import { submitDialog, syncDialog } from "./dialogs";
import { basename, parentIds, prStatus, relativeTime, stackTree, trackLabel } from "./format";
import { currentSettings, sessionFor } from "./sessions";

function useSession(session: GraphiteSession): SessionState {
  return useSyncExternalStore(session.subscribe, session.getState);
}

export function GraphiteTab(props: ViewProps) {
  const ctx = usePluginContext();
  const tab = tabViewProps(props);
  const resource = tab?.resource;
  const session = useMemo(() => (tab && resource?.granted ? sessionFor(ctx, tab.tabId, resource.uri) : null), [ctx, tab?.tabId, resource?.uri, resource?.granted]);

  // Refresh whenever the tab comes to the front (and when it first shows).
  const active = tab?.active ?? false;
  useEffect(() => {
    if (session && active) void session.refresh();
  }, [session, active]);

  if (!resource) return <EmptyState icon="git-merge" title="No folder" description="Open a folder, then run “Open in Graphite” from its context menu, the command palette or Extensions in the sidebar." />;
  if (!resource.uri.startsWith("file:")) return <EmptyState icon="git-merge" title="Not a local folder" description="Graphite works on folders on this computer." />;
  if (!resource.granted || !session) return <EmptyState icon="lock" title="No access" description="Allow access to this folder (above) to use Graphite here again." />;
  return <Repository session={session} tabId={tab!.tabId} maxDiffLines={currentSettings().maxDiffLines} />;
}

function Repository({ session, tabId, maxDiffLines }: { session: GraphiteSession; tabId: string; maxDiffLines: number }) {
  const ctx = usePluginContext();
  const s = useSession(session);

  // Keep the tab title on the branch name.
  const head = s.snapshot?.tree.head;
  const folder = s.root ? basename(s.root) : null;
  const lastTitle = useRef<string | null>(null);
  useEffect(() => {
    if (!folder || !s.snapshot) return;
    const title = `${folder} · ${head ?? "detached"}`;
    if (title === lastTitle.current) return;
    lastTitle.current = title;
    ctx.workbench.updateTab(tabId, { title });
  }, [ctx, tabId, folder, head, s.snapshot]);

  if (s.phase === "loading") return <Spinner label="Reading the stacks" />;
  if (s.phase === "failed" && s.failure) return <Failure session={session} failure={s.failure} />;
  const snap = s.snapshot!;
  const busy = s.busy !== null;
  const current = head ? snap.stacks.nodes.get(head) : undefined;

  return (
    <Stack grow>
      <Toolbar aria-label="Graphite">
        <Inline gap="s" padding="s" grow>
          <Badge tone={head ? "accent" : "warning"}>{head ?? (snap.rebasing ? "restacking" : "detached HEAD")}</Badge>
          {head && !current && <Text size="s" tone="muted">not tracked by Graphite</Text>}
          {current?.parent && <Text size="s" tone="muted">{`on ${current.parent}`}</Text>}
          {s.busy && <Spinner size="s" label={`${s.busy}…`} />}
        </Inline>
        <Inline gap="xs" padding="s">
          <Button size="s" variant="ghost" icon="refresh" aria-label="Refresh (R)" isDisabled={busy} onPress={() => void session.refresh()} />
          <Button size="s" variant="ghost" icon="chevron-down" aria-label="Down: check out the parent (D)" isDisabled={busy || !current || current.trunk} onPress={() => void session.down()} />
          <Button size="s" variant="ghost" icon="chevron-up" aria-label="Up: check out a child (U)" isDisabled={busy || !current?.children.length} onPress={() => void session.up()} />
          <Button size="s" variant="ghost" icon="cloud" isDisabled={busy || snap.rebasing} onPress={() => void syncDialog(ctx, session)}>
            Sync
          </Button>
          <Button size="s" variant="ghost" icon="upload" isDisabled={busy || snap.rebasing || !current || current.trunk} onPress={() => void submitDialog(ctx, session)}>
            Submit
          </Button>
          <Button size="s" variant="ghost" icon="git-merge" isDisabled={busy || snap.rebasing || !current} onPress={() => void session.restack()}>
            Restack
          </Button>
          <Button size="s" variant="ghost" icon="undo" isDisabled={busy || snap.rebasing} onPress={() => void session.undo()}>
            Undo
          </Button>
        </Inline>
      </Toolbar>
      {s.notice && (
        <Banner tone={s.notice.tone} title={s.notice.title} onDismiss={() => session.dismissNotice()}>
          {s.notice.detail}
        </Banner>
      )}
      {snap.rebasing && <ConflictBanner session={session} s={s} />}
      <Split defaultSize={380} minSize={260} maxSize={720} separatorLabel="Resize panels">
        <Stack grow>
          <ScrollView axis="y">
            <Stack gap="xs" padding="xs">
              <StacksSection session={session} s={s} />
              <UntrackedSection session={session} s={s} />
              <ChangesSection session={session} s={s} />
              {!snap.prsKnown && (
                <Text size="xs" tone="muted">
                  Pull request status isn't shown: open the tab on the repository's top-level folder so it can read Graphite's PR cache.
                </Text>
              )}
            </Stack>
          </ScrollView>
          {!snap.rebasing && <ChangeBox session={session} s={s} />}
        </Stack>
        <Stack grow>
          <DetailPane session={session} s={s} maxDiffLines={maxDiffLines} />
        </Stack>
      </Split>
    </Stack>
  );
}

function Failure({ session, failure }: { session: GraphiteSession; failure: NonNullable<SessionState["failure"]> }) {
  const retry = (
    <Button icon="refresh" onPress={() => void session.refresh()}>
      Try Again
    </Button>
  );
  switch (failure.kind) {
    case "notRepository":
      return <EmptyState icon="git-merge" title="Not a git repository" description="This folder is not inside a git repository. Run “Open in Graphite” on a folder that is." actions={retry} />;
    case "gtMissing":
      return <EmptyState icon="terminal" title="The Graphite CLI is not installed" description="Install it (brew install withgraphite/tap/graphite, or npm install -g @withgraphite/graphite-cli) and try again." actions={retry} />;
    case "gitMissing":
      return <EmptyState icon="terminal" title="Git is not installed" description="Install git (on macOS: xcode-select --install) and try again." actions={retry} />;
    default:
      return <EmptyState icon="error" title="Could not read the stacks" description={failure.message} actions={retry} />;
  }
}

function ConflictBanner({ session, s }: { session: GraphiteSession; s: SessionState }) {
  const conflicts = s.snapshot!.tree.changes.filter((c) => c.kind === "conflict").length;
  const busy = s.busy !== null;
  return (
    <Banner
      tone="warning"
      title="A restack stopped on a conflict"
      actions={
        <Inline gap="xs">
          <Button size="s" variant="primary" isDisabled={busy || conflicts > 0} onPress={() => void session.continue()}>
            Continue
          </Button>
          <Button size="s" variant="danger" isDisabled={busy} onPress={() => void session.abort()}>
            Abort
          </Button>
        </Inline>
      }
    >
      {conflicts ? `Resolve ${conflicts} conflicted file${conflicts === 1 ? "" : "s"} in your editor and mark each resolved (under Changes), then Continue.` : "All conflicts are resolved: Continue to finish the restack."}
    </Banner>
  );
}

// ---------------------------------------------------------------------------
// Left: stacks, untracked branches, changes, and the change box

function StacksSection({ session, s }: { session: GraphiteSession; s: SessionState }) {
  const snap = s.snapshot!;
  const items = useMemo(() => stackTree(snap.stacks, snap.tree.head), [snap]);
  const parents = useMemo(() => parentIds(items), [items]);
  // Everything starts expanded; remember what the user collapses.
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(new Set());
  const expanded = useMemo(() => parents.filter((id) => !collapsed.has(id)), [parents, collapsed]);
  const selected = s.selection?.type === "branch" && snap.stacks.nodes.has(s.selection.name) ? s.selection.name : null;
  return (
    <Disclosure variant="section" title="Stacks">
      <Tree
        aria-label="Stacks"
        items={items}
        selectedKey={selected}
        expandedKeys={expanded}
        onExpandedChange={(keys) => setCollapsed(new Set(parents.filter((id) => !keys.has(id))))}
        onAction={(name) => void session.select({ type: "branch", name })}
      />
      <Text size="xs" tone="muted">
        Select a branch to see its pull request, commits and changes.
      </Text>
    </Disclosure>
  );
}

function UntrackedSection({ session, s }: { session: GraphiteSession; s: SessionState }) {
  const untracked = s.snapshot!.stacks.untracked;
  if (!untracked.length) return null;
  const sel = s.selection?.type === "branch" ? s.selection.name : null;
  return (
    <Disclosure variant="section" title={`Not in Graphite (${untracked.length})`} defaultExpanded={false}>
      <ListBox
        aria-label="Branches Graphite doesn't track"
        selectionMode="single"
        selectedKeys={sel && untracked.some((b) => b.name === sel) ? [sel] : []}
        onSelectionChange={(keys) => {
          const [name] = [...keys];
          if (name) void session.select({ type: "branch", name });
        }}
        items={untracked.map((b) => ({ id: b.name, label: b.name, description: b.subject, icon: "git-branch", trailing: relativeTime(b.time) }))}
      />
    </Disclosure>
  );
}

const CHANGE_ICON: Record<Change["kind"], string> = { changed: "pencil", untracked: "plus", conflict: "warning" };

function ChangesSection({ session, s }: { session: GraphiteSession; s: SessionState }) {
  const changes = s.snapshot!.tree.changes;
  if (!changes.length) return null;
  const sel = s.selection?.type === "file" ? s.selection.path : null;
  return (
    <Disclosure variant="section" title={`Changes (${changes.length})`}>
      <ListBox
        aria-label="Changed files"
        selectionMode="single"
        selectedKeys={sel ? [sel] : []}
        onSelectionChange={(keys) => {
          const [path] = [...keys];
          if (path !== undefined) void session.select({ type: "file", path });
        }}
        items={changes.map((c) => ({
          id: c.path,
          label: basename(c.path),
          description: c.path.includes("/") ? c.path.slice(0, c.path.lastIndexOf("/")) : undefined,
          icon: CHANGE_ICON[c.kind],
          trailing: c.kind === "conflict" ? "conflict" : c.kind === "untracked" ? "new" : c.staged ? "staged" : undefined,
        }))}
      />
    </Disclosure>
  );
}

/** Commit the working tree: as a new branch on top, or into the current branch. */
function ChangeBox({ session, s }: { session: GraphiteSession; s: SessionState }) {
  const { message, name, all } = s.draft;
  const snap = s.snapshot!;
  const busy = s.busy !== null;
  const head = snap.tree.head;
  const node = head ? snap.stacks.nodes.get(head) : undefined;
  const hasChanges = snap.tree.changes.length > 0;
  const staged = snap.tree.changes.some((c) => c.staged);
  const willCommit = all ? hasChanges : staged;
  return (
    <Stack gap="s" padding="s">
      <TextField aria-label="Commit message" placeholder="Commit message" value={message} onChange={(v) => session.setDraft({ message: v })} />
      <TextField aria-label="Branch name" placeholder="Branch name (optional, for Create)" value={name} onChange={(v) => session.setDraft({ name: v })} />
      <Inline justify="between" wrap gap="xs">
        <Switch isSelected={all} onChange={(v) => session.setDraft({ all: v })}>
          Stage all
        </Switch>
        <Inline gap="xs">
          <Button size="s" variant="ghost" isDisabled={busy || !node || node.trunk || !willCommit} onPress={() => void session.modify({ message, all, newCommit: true })}>
            Commit
          </Button>
          <Button size="s" variant="ghost" isDisabled={busy || !node || node.trunk || (!willCommit && !message.trim())} onPress={() => void session.modify({ message, all, newCommit: false })}>
            Amend
          </Button>
          <Button size="s" variant="primary" icon="plus" isDisabled={busy || !head || (!message.trim() && !name.trim())} onPress={() => void session.create({ message, name, all, insert: false })}>
            Create
          </Button>
        </Inline>
      </Inline>
    </Stack>
  );
}

// ---------------------------------------------------------------------------
// Right: the selected branch or file

function DetailPane({ session, s, maxDiffLines }: { session: GraphiteSession; s: SessionState; maxDiffLines: number }) {
  const sel = s.selection;
  if (!sel) return <EmptyState icon="git-branch" title="Nothing selected" description="Select a branch to see its pull request and changes, or a changed file to see its diff." />;
  return (
    <ScrollView axis="y">
      <Stack gap="s" padding="s">
        {sel.type === "branch" ? <BranchHeader session={session} s={s} name={sel.name} /> : <FileHeader session={session} s={s} />}
        <DetailBody s={s} maxDiffLines={maxDiffLines} />
      </Stack>
    </ScrollView>
  );
}

function BranchHeader({ session, s, name }: { session: GraphiteSession; s: SessionState; name: string }) {
  const ctx = usePluginContext();
  const snap = s.snapshot!;
  const node = snap.stacks.nodes.get(name);
  const local = node?.local ?? snap.stacks.untracked.find((b) => b.name === name) ?? null;
  const isCurrent = snap.tree.head === name;
  const busy = s.busy !== null || snap.rebasing;
  return (
    <Stack gap="s">
      <Inline gap="s" wrap>
        <Text weight="semibold">{name}</Text>
        {isCurrent && <Badge tone="accent">current</Badge>}
        {node?.trunk && <Badge>trunk</Badge>}
        {!node && <Badge tone="warning">not in Graphite</Badge>}
        {node?.needsRestack && <Badge tone="warning">needs restack</Badge>}
      </Inline>
      <Inline gap="xs" wrap>
        {!isCurrent && local && (
          <Button size="s" variant="secondary" icon="check" isDisabled={busy} onPress={() => void session.checkout(name)}>
            Check Out
          </Button>
        )}
        {!node && (
          <Button size="s" variant="secondary" icon="plus" isDisabled={busy} onPress={() => void session.track(name)}>
            Track…
          </Button>
        )}
        {node && !node.trunk && <TrackedActions ctx={ctx} session={session} node={node} isCurrent={isCurrent} busy={busy} />}
        {node?.trunk && (
          <Button size="s" variant="ghost" icon="cloud" isDisabled={busy} onPress={() => void syncDialog(ctx, session)}>
            Sync…
          </Button>
        )}
      </Inline>
      {node?.pr && <PullRequestView session={session} node={node} busy={s.busy !== null} />}
      <PropertyList
        items={[
          ...(node?.parent ? [{ label: "Parent", value: node.parent }] : []),
          ...(node?.base ? [{ label: "Based on", value: node.base.slice(0, 10) }] : []),
          ...(local ? [{ label: "Tip", value: `${local.oid.slice(0, 10)} · ${local.subject}` }, { label: "Last commit", value: relativeTime(local.time) }] : []),
          ...(local?.upstream ? [{ label: "Upstream", value: `${local.upstream} ${trackLabel(local)}`.trim() }] : []),
        ]}
      />
    </Stack>
  );
}

function TrackedActions({ ctx, session, node, isCurrent, busy }: { ctx: PluginContext; session: GraphiteSession; node: StackNode; isCurrent: boolean; busy: boolean }) {
  return (
    <>
      <Button size="s" variant="ghost" icon="upload" isDisabled={busy} onPress={() => void submitDialog(ctx, session, node.name)}>
        Submit…
      </Button>
      {node.needsRestack && (
        <Button size="s" variant="ghost" icon="git-merge" isDisabled={busy} onPress={() => void session.restack(node.name)}>
          Restack
        </Button>
      )}
      <Button size="s" variant="ghost" icon="forward" isDisabled={busy} onPress={() => void session.move(node.name)}>
        Move…
      </Button>
      {isCurrent && (
        <>
          <Button size="s" variant="ghost" icon="pencil" isDisabled={busy} onPress={() => void session.rename()}>
            Rename…
          </Button>
          <Button size="s" variant="ghost" icon="git-commit" isDisabled={busy} onPress={() => void session.squash()}>
            Squash
          </Button>
          <Button size="s" variant="ghost" icon="minimize" isDisabled={busy} onPress={() => void session.fold()}>
            Fold into Parent
          </Button>
        </>
      )}
      <Button size="s" variant="ghost" icon="trash" isDisabled={busy} onPress={() => void session.delete(node.name)}>
        Delete
      </Button>
    </>
  );
}

function PullRequestView({ session, node, busy }: { session: GraphiteSession; node: StackNode; busy: boolean }) {
  const pr = node.pr!;
  const status = prStatus(pr);
  return (
    <Stack gap="xs">
      <Inline gap="s" wrap>
        <Text weight="semibold">{`#${pr.number} ${pr.title}`}</Text>
        <Badge tone={status.tone}>{status.label}</Badge>
        <Button size="s" variant="ghost" icon="external" isDisabled={busy} onPress={() => void session.openPr(node.name)}>
          Open
        </Button>
      </Inline>
      {pr.base && node.parent && pr.base !== node.parent && (
        <Text size="s" tone="warning">
          {`The PR's base is ${pr.base}, but the branch is on ${node.parent}: submit to update it.`}
        </Text>
      )}
      {pr.body.trim() && (
        <Disclosure title="Description" defaultExpanded={false}>
          <Markdown source={pr.body} compact aria-label="Pull request description" />
        </Disclosure>
      )}
    </Stack>
  );
}

function FileHeader({ session, s }: { session: GraphiteSession; s: SessionState }) {
  const change = changeFor(s.snapshot, s.selection);
  if (!change) return <Text tone="muted">{s.selection?.type === "file" ? s.selection.path : ""}</Text>;
  return (
    <Inline gap="s" wrap>
      <Text weight="semibold" truncate title={change.path}>
        {change.path}
      </Text>
      <Badge tone={change.kind === "conflict" ? "danger" : change.kind === "untracked" ? "success" : "neutral"}>{change.kind === "conflict" ? "Conflict" : change.kind === "untracked" ? "New file" : change.staged ? "Staged" : "Changed"}</Badge>
      {change.kind === "conflict" && (
        <Button size="s" variant="secondary" icon="check" isDisabled={s.busy !== null} onPress={() => void session.markResolved(change.path)}>
          Mark Resolved
        </Button>
      )}
    </Inline>
  );
}

function DetailBody({ s, maxDiffLines }: { s: SessionState; maxDiffLines: number }) {
  if (s.detailError) return <Banner tone="danger" title="Could not load the details">{s.detailError}</Banner>;
  if (!s.detail) return s.detailLoading ? <Spinner label="Loading" /> : null;
  const { commits, diff, capped } = s.detail;
  const isFile = s.selection?.type === "file";
  return (
    <Stack gap="s">
      {!isFile && commits.length > 0 && (
        <Disclosure variant="section" title={`Commits (${commits.length})`}>
          <DataTable
            aria-label="Commits"
            columns={[
              { id: "subject", title: "Message" },
              { id: "author", title: "Author" },
              { id: "date", title: "Date" },
              { id: "hash", title: "Commit" },
            ]}
            rows={commits.map((c) => ({ id: c.hash, cells: { subject: c.subject, author: c.author, date: relativeTime(c.time), hash: c.shortHash } }))}
          />
        </Disclosure>
      )}
      {capped && (
        <Banner tone="warning" title="Diff too large">
          The diff was cut at 16 MiB.
        </Banner>
      )}
      {(isFile || diff) && <DiffView aria-label="Changes" diff={diff} maxLines={maxDiffLines} emptyText={isFile ? "No textual changes." : "No changes."} />}
    </Stack>
  );
}
