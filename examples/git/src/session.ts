// One Git tab's state and actions, independent of React: the view renders
// `state` and calls these methods; the plugin's keyboard commands call the
// same methods on the tab in front. Everything that asks the user something
// goes through `SessionUi`, so tests can drive a session against a real
// repository without a UI.

import { graphRows } from "./git/graph";
import { buildPatch, parsePatch, truncateDiff, type TruncatedDiff } from "./git/patch";
import { groupStatus, type Branch, type Commit, type CommitDetails, type FileGroups, type StatusEntry } from "./git/porcelain";
import { cmd } from "./git/commands";
import { GitError, GitRepo, type DiffSource, type GitExec, type Snapshot } from "./git/repo";

export interface GitSettings {
  diffMode: "unified" | "split";
  commitsPerPage: number;
  confirmDestructive: boolean;
  showUntracked: boolean;
  fileTree: boolean;
  maxDiffLines: number;
  networkTimeoutSeconds: number;
}

export const DEFAULT_SETTINGS: GitSettings = {
  diffMode: "unified",
  commitsPerPage: 100,
  confirmDestructive: true,
  showUntracked: true,
  fileTree: false,
  maxDiffLines: 3000,
  networkTimeoutSeconds: 120,
};

export interface SessionUi {
  confirm(options: { title: string; message?: string; confirmLabel?: string; destructive?: boolean }): Promise<boolean>;
  prompt(options: { title: string; message?: string; value?: string; placeholder?: string }): Promise<string | undefined>;
  notify(options: { kind: "info" | "success" | "warning" | "error"; message: string; detail?: string }): void;
  /** Run a long task with a cancellable progress indicator. */
  progress<T>(title: string, task: (signal: AbortSignal) => Promise<T>): Promise<T>;
}

export type Selection =
  | { type: "file"; source: DiffSource; path: string }
  | { type: "commit"; hash: string }
  | { type: "stash"; ref: string }
  | { type: "branch"; ref: string };

export type Panel = "files" | "branches" | "commits" | "stash";

export interface DiffState {
  /** The full diff text git returned. */
  full: string;
  /** What is shown (cut at the line limit). */
  shown: TruncatedDiff;
  /** Git's output was cut by the exec output cap. */
  capped: boolean;
  /** For commits, stashes and branch tips. */
  details?: CommitDetails;
}

export interface SessionState {
  phase: "loading" | "ready" | "failed";
  /** Why the repository can't be shown (`phase: "failed"`). */
  failure: { kind: GitError["kind"]; message: string } | null;
  root: string | null;
  snapshot: Snapshot | null;
  groups: FileGroups;
  commits: Commit[];
  graph: string[];
  hasMoreCommits: boolean;
  panel: Panel;
  selection: Selection | null;
  diff: DiffState | null;
  diffLoading: boolean;
  diffError: string | null;
  diffLimit: number;
  diffMode: "unified" | "split";
  fileTree: boolean;
  /** What a long action is doing, e.g. "Pushing". */
  busy: string | null;
  /** The last action's failure, shown above the panels until dismissed. */
  notice: { tone: "danger" | "warning"; title: string; detail: string } | null;
  message: { summary: string; body: string; amend: boolean };
}

const EMPTY_GROUPS: FileGroups = { conflicts: [], staged: [], unstaged: [], untracked: [] };

export function sameSelection(a: Selection | null, b: Selection | null): boolean {
  if (!a || !b || a.type !== b.type) return a === b;
  switch (a.type) {
    case "file":
      return b.type === "file" && a.source === b.source && a.path === b.path;
    case "commit":
      return b.type === "commit" && a.hash === b.hash;
    case "stash":
      return b.type === "stash" && a.ref === b.ref;
    case "branch":
      return b.type === "branch" && a.ref === b.ref;
  }
}

/** The status entry a file selection points at. */
export function entryFor(groups: FileGroups, sel: Selection | null): StatusEntry | null {
  if (sel?.type !== "file") return null;
  const list = sel.source === "conflict" ? groups.conflicts : groups[sel.source];
  return list.find((e) => e.path === sel.path) ?? null;
}

export interface HunkEvent {
  action: string;
  hunk: number;
  /** Line indices into the hunk (line actions only). */
  lines?: number[];
}

export class GitSession {
  private repo: GitRepo | null = null;
  private listeners = new Set<() => void>();
  private diffToken = 0;
  private refreshing: Promise<void> | null = null;
  state: SessionState;

  constructor(
    private readonly exec: GitExec,
    private readonly ui: SessionUi,
    private readonly settings: GitSettings = DEFAULT_SETTINGS,
  ) {
    this.state = {
      phase: "loading",
      failure: null,
      root: null,
      snapshot: null,
      groups: EMPTY_GROUPS,
      commits: [],
      graph: [],
      hasMoreCommits: false,
      panel: "files",
      selection: null,
      diff: null,
      diffLoading: false,
      diffError: null,
      diffLimit: settings.maxDiffLines,
      diffMode: settings.diffMode,
      fileTree: settings.fileTree,
      busy: null,
      notice: null,
      message: { summary: "", body: "", amend: false },
    };
  }

  subscribe = (fn: () => void) => {
    this.listeners.add(fn);
    return () => void this.listeners.delete(fn);
  };

  getState = () => this.state;

  private set(patch: Partial<SessionState>) {
    this.state = { ...this.state, ...patch };
    for (const fn of this.listeners) fn();
  }

  // -------------------------------------------------------------------------
  // Loading

  /** Reload everything; concurrent calls share one run. */
  refresh(): Promise<void> {
    this.refreshing ??= this.load().finally(() => (this.refreshing = null));
    return this.refreshing;
  }

  private async load(): Promise<void> {
    try {
      this.repo ??= await GitRepo.open(this.exec);
      const repo = this.repo;
      const pageSize = Math.max(this.settings.commitsPerPage, this.state.commits.length);
      const [snapshot, log] = await Promise.all([repo.snapshot(this.settings.showUntracked), repo.log(0, pageSize)]);
      const groups = groupStatus(snapshot.status.entries);
      const selection = this.keepSelection(groups, snapshot, log.commits);
      this.set({ phase: "ready", failure: null, root: repo.root, snapshot, groups, commits: log.commits, graph: graphRows(log.commits), hasMoreCommits: log.hasMore, selection });
      await this.loadDiff(true);
    } catch (e) {
      const err = asGitError(e);
      if (this.state.phase !== "ready" || err.kind === "notRepository" || err.kind === "gitMissing") {
        this.repo = null;
        this.set({ phase: "failed", failure: { kind: err.kind, message: err.message } });
      } else this.fail("Could not refresh", err);
    }
  }

  /** The selection after a refresh: the same item, or the same file in another section, or nothing. */
  private keepSelection(groups: FileGroups, snapshot: Snapshot, commits: readonly Commit[]): Selection | null {
    const sel = this.state.selection;
    if (!sel) return null;
    switch (sel.type) {
      case "file": {
        if (entryFor(groups, sel)) return sel;
        const order: DiffSource[] = ["conflict", "unstaged", "staged", "untracked"];
        for (const source of order) if (entryFor(groups, { ...sel, source })) return { ...sel, source };
        return null;
      }
      case "commit":
        return commits.some((c) => c.hash === sel.hash) ? sel : null;
      case "stash":
        return snapshot.stashes.some((s) => s.ref === sel.ref) ? sel : null;
      case "branch":
        return snapshot.branches.some((b) => b.ref === sel.ref) ? sel : null;
    }
  }

  async loadMoreCommits(): Promise<void> {
    const repo = this.repo;
    if (!repo || !this.state.hasMoreCommits) return;
    try {
      const page = await repo.log(this.state.commits.length, this.settings.commitsPerPage);
      const commits = [...this.state.commits, ...page.commits];
      this.set({ commits, graph: graphRows(commits), hasMoreCommits: page.hasMore });
    } catch (e) {
      this.fail("Could not load more commits", e);
    }
  }

  setPanel(panel: Panel) {
    this.set({ panel });
  }

  setDiffMode(mode: "unified" | "split") {
    this.set({ diffMode: mode });
  }

  setFileTree(tree: boolean) {
    this.set({ fileTree: tree });
  }

  dismissNotice() {
    this.set({ notice: null });
  }

  async select(selection: Selection | null): Promise<void> {
    if (sameSelection(selection, this.state.selection) && this.state.diff) return;
    this.set({ selection, diffLimit: this.settings.maxDiffLines });
    await this.loadDiff(false);
  }

  /** Show more of a cut diff. */
  showMore() {
    const diff = this.state.diff;
    if (!diff) return;
    const diffLimit = this.state.diffLimit * 2;
    this.set({ diffLimit, diff: { ...diff, shown: truncateDiff(diff.full, diffLimit) } });
  }

  private async loadDiff(keep: boolean): Promise<void> {
    const repo = this.repo;
    const sel = this.state.selection;
    const token = ++this.diffToken;
    if (!repo || !sel) {
      this.set({ diff: null, diffLoading: false, diffError: null });
      return;
    }
    this.set({ diffLoading: true, diffError: null, ...(keep ? {} : { diff: null }) });
    try {
      let full = "";
      let capped = false;
      let details: CommitDetails | undefined;
      if (sel.type === "file") {
        const entry = entryFor(this.state.groups, sel);
        if (entry) {
          const r = await repo.diff(entry, sel.source);
          full = r.text;
          capped = r.truncated;
        }
      } else if (sel.type === "stash") {
        const r = await repo.showStash(sel.ref);
        full = r.text;
        capped = r.truncated;
      } else {
        const rev = sel.type === "commit" ? sel.hash : sel.ref;
        details = (await repo.showCommit(rev)) ?? undefined;
        full = details?.diff ?? "";
      }
      if (token !== this.diffToken) return;
      this.set({ diff: { full, shown: truncateDiff(full, this.state.diffLimit), capped, ...(details ? { details } : {}) }, diffLoading: false });
    } catch (e) {
      if (token !== this.diffToken) return;
      this.set({ diff: null, diffLoading: false, diffError: asGitError(e).message });
    }
  }

  // -------------------------------------------------------------------------
  // Actions. Each runs one git operation, reports failures, then refreshes.

  private async act(title: string, task: (repo: GitRepo) => Promise<unknown>): Promise<boolean> {
    const repo = this.repo;
    if (!repo || this.state.busy) return false;
    this.set({ busy: title, notice: null });
    let ok = true;
    try {
      await task(repo);
    } catch (e) {
      ok = false;
      const err = asGitError(e);
      if (err.kind !== "cancelled") this.fail(`${title} failed`, err);
    } finally {
      this.set({ busy: null });
    }
    await this.refresh();
    return ok;
  }

  private fail(title: string, e: unknown) {
    const err = asGitError(e);
    const detail = err.kind === "auth" ? `${err.message}\n\nGit could not sign in. Atomo runs git without a terminal or your SSH agent, so it can only use credentials stored in a credential helper (e.g. the macOS keychain) or SSH keys without a passphrase.` : err.kind === "timeout" ? `${err.message} Check your connection, or raise the timeout in the plugin's settings.` : err.message;
    this.set({ notice: { tone: err.kind === "conflict" ? "warning" : "danger", title, detail } });
  }

  private async confirm(title: string, message: string, confirmLabel: string): Promise<boolean> {
    if (!this.settings.confirmDestructive) return true;
    return this.ui.confirm({ title, message, confirmLabel, destructive: true });
  }

  /** Stage the selected file if it has unstaged changes, otherwise unstage it. */
  async toggleSelected(): Promise<void> {
    const sel = this.state.selection;
    const entry = entryFor(this.state.groups, sel);
    if (!entry || sel?.type !== "file") return;
    if (sel.source === "staged") await this.unstage(entry);
    else await this.stage(entry);
  }

  stage(entry: StatusEntry) {
    return this.act("Stage", (r) => r.stage(entry.origPath && entry.kind === "rename" ? [entry.path, entry.origPath] : [entry.path]));
  }

  unstage(entry: StatusEntry) {
    return this.act("Unstage", (r) => r.unstage(entry.origPath && entry.kind === "rename" ? [entry.path, entry.origPath] : [entry.path]));
  }

  stageAll() {
    return this.act("Stage all", (r) => r.stageAll());
  }

  unstageAll() {
    return this.act("Unstage all", (r) => r.unstageAll());
  }

  async discard(entry: StatusEntry, source: DiffSource): Promise<void> {
    if (source === "untracked") {
      if (!(await this.confirm(`Delete “${entry.path}”?`, "This untracked file is not in git, so it can't be recovered.", "Delete"))) return;
      await this.act("Delete", (r) => r.clean([entry.path]));
      return;
    }
    if (!(await this.confirm(`Discard changes to “${entry.path}”?`, "Unstaged changes to this file will be lost.", "Discard"))) return;
    await this.act("Discard", (r) => r.discard([entry.path]));
  }

  resolve(entry: StatusEntry, how: "ours" | "theirs" | "marked") {
    return this.act(how === "marked" ? "Mark as resolved" : `Use ${how}`, (r) => (how === "marked" ? r.stage([entry.path]) : r.resolveWith(how, entry.path)));
  }

  async abortMerge(): Promise<void> {
    if (!(await this.confirm("Abort the merge?", "The merge's changes, including resolved conflicts, will be lost.", "Abort Merge"))) return;
    await this.act("Abort merge", (r) => r.abortMerge());
  }

  /** A DiffView hunk or line action on the selected file. */
  async diffAction(event: HunkEvent): Promise<void> {
    const sel = this.state.selection;
    const entry = entryFor(this.state.groups, sel);
    const text = this.state.diff?.shown.text;
    if (sel?.type !== "file" || !entry || !text) return;
    const file = parsePatch(text)[0];
    if (!file) return;
    const lines = event.lines ?? "all";
    const what = event.lines ? "lines" : "hunk";
    switch (event.action) {
      case "stage":
        await this.act(`Stage ${what}`, async (r) => {
          // An untracked file must be known to the index before part of it can be staged.
          if (sel.source === "untracked") await r.run(cmd.intentToAdd([entry.path]));
          try {
            await r.apply(buildPatch(file, event.hunk, lines, "forward"), { cached: true, reverse: false });
          } catch (e) {
            if (sel.source === "untracked") await r.unstage([entry.path]).catch(() => {});
            throw e;
          }
        });
        return;
      case "unstage":
        await this.act(`Unstage ${what}`, (r) => r.apply(buildPatch(file, event.hunk, lines, "reverse"), { cached: true, reverse: true }));
        return;
      case "discard":
        if (!(await this.confirm(`Discard these ${what === "hunk" ? "changes" : "lines"}?`, `They will be removed from “${entry.path}” and can't be recovered.`, "Discard"))) return;
        await this.act(`Discard ${what}`, (r) => r.apply(buildPatch(file, event.hunk, lines, "reverse"), { cached: false, reverse: true }));
        return;
    }
  }

  // Commit

  setMessage(patch: Partial<SessionState["message"]>) {
    this.set({ message: { ...this.state.message, ...patch } });
  }

  /** Toggle amend; an empty message box gets the last commit's message to edit. */
  async setAmend(amend: boolean): Promise<void> {
    this.setMessage({ amend });
    if (!amend || !this.repo || this.state.message.summary.trim()) return;
    const last = await this.repo.lastCommitMessage().catch(() => "");
    const [summary = "", ...rest] = last.split("\n");
    this.setMessage({ summary, body: rest.join("\n").replace(/^\n+/, "") });
  }

  async commit(): Promise<boolean> {
    const { summary, body, amend } = this.state.message;
    if (!summary.trim()) {
      this.set({ notice: { tone: "warning", title: "Nothing to commit yet", detail: "Write a summary for the commit." } });
      return false;
    }
    const nothingStaged = this.state.groups.staged.length === 0;
    if (nothingStaged && !amend) {
      this.set({ notice: { tone: "warning", title: "Nothing staged", detail: "Stage the changes to commit first (select a file and choose Stage, or Stage All)." } });
      return false;
    }
    const message = body.trim() ? `${summary.trim()}\n\n${body.trim()}\n` : `${summary.trim()}\n`;
    const ok = await this.act(amend ? "Amend" : "Commit", (r) => r.commit(message, amend));
    if (ok) {
      this.setMessage({ summary: "", body: "", amend: false });
      this.ui.notify({ kind: "success", message: amend ? "Commit amended" : "Committed", detail: summary.trim() });
    }
    return ok;
  }

  // Branches

  private branch(ref: string): Branch | undefined {
    return this.state.snapshot?.branches.find((b) => b.ref === ref);
  }

  async checkout(ref: string): Promise<void> {
    const branch = this.branch(ref);
    const branches = this.state.snapshot?.branches ?? [];
    if (!branch || branch.current) return;
    await this.act(`Switch to ${branch.name}`, (r) => r.checkout(branch, branches));
  }

  async checkoutCommit(hash: string): Promise<void> {
    if (!(await this.confirm("Check out this commit?", "HEAD will be detached: new commits won't belong to any branch until you create one.", "Check Out"))) return;
    await this.act("Check out", (r) => r.checkoutDetached(hash));
  }

  async createBranch(from?: string): Promise<void> {
    const repo = this.repo;
    if (!repo) return;
    const name = (await this.ui.prompt({ title: "New Branch", message: from ? `Create a branch at ${from.slice(0, 12)} and switch to it.` : "Create a branch at HEAD and switch to it.", placeholder: "feature/name" }))?.trim();
    if (!name) return;
    if (!(await repo.isValidBranchName(name).catch(() => false))) {
      this.set({ notice: { tone: "warning", title: "Invalid branch name", detail: `“${name}” is not a valid branch name.` } });
      return;
    }
    await this.act("Create branch", (r) => r.createBranch(name, from));
  }

  async deleteBranch(ref: string): Promise<void> {
    const branch = this.branch(ref);
    if (!branch || branch.remote || branch.current) return;
    if (!(await this.confirm(`Delete branch “${branch.name}”?`, "Only the branch name is removed; its commits stay if another branch contains them.", "Delete"))) return;
    try {
      await this.repo?.deleteBranch(branch.name, false);
      await this.refresh();
    } catch (e) {
      const err = asGitError(e);
      if (err.kind !== "notFullyMerged") {
        this.fail("Delete branch failed", err);
        return;
      }
      const force = await this.ui.confirm({ title: `“${branch.name}” is not fully merged`, message: "Its commits are not in your current branch or its upstream and may be lost. Delete it anyway?", confirmLabel: "Delete Anyway", destructive: true });
      if (force) await this.act("Delete branch", (r) => r.deleteBranch(branch.name, true));
    }
  }

  // Remotes

  private async network(title: string, run: (r: GitRepo, signal: AbortSignal, timeoutMs: number) => Promise<{ stderr: string; stdout: string }>, done: string): Promise<boolean> {
    const repo = this.repo;
    if (!repo || this.state.busy) return false;
    this.set({ busy: title, notice: null });
    const timeoutMs = this.settings.networkTimeoutSeconds * 1000;
    let ok = false;
    try {
      const r = await this.ui.progress(`${title}…`, (signal) => run(repo, signal, timeoutMs));
      ok = true;
      this.ui.notify({ kind: "success", message: done, detail: lastLine(r.stderr || r.stdout) });
    } catch (e) {
      const err = asGitError(e);
      if (err.kind === "noUpstream") {
        this.set({ busy: null });
        return await this.publish();
      }
      if (err.kind !== "cancelled") {
        this.fail(`${title} failed`, err);
        this.ui.notify({ kind: "error", message: `${title} failed`, detail: err.message });
      }
    } finally {
      this.set({ busy: null });
    }
    await this.refresh();
    return ok;
  }

  fetch() {
    return this.network("Fetching", (r, signal, timeoutMs) => r.fetch({ signal, timeoutMs }), "Fetched");
  }

  pull() {
    return this.network("Pulling", (r, signal, timeoutMs) => r.pull({ signal, timeoutMs }), "Pulled");
  }

  push() {
    return this.network("Pushing", (r, signal, timeoutMs) => r.push({ signal, timeoutMs }), "Pushed");
  }

  /** Push a branch that has no upstream yet, after asking where to. */
  private async publish(): Promise<boolean> {
    const repo = this.repo;
    const head = this.state.snapshot?.status.branch.head;
    if (!repo || !head) return false;
    const remotes: string[] = await repo.remotes().catch(() => []);
    const remote = remotes.includes("origin") ? "origin" : remotes[0];
    if (!remote) {
      this.set({ notice: { tone: "warning", title: "No remote", detail: "This repository has no remote to push to." } });
      return false;
    }
    const ok = await this.ui.confirm({ title: `Publish “${head}”?`, message: `The branch has no upstream. Push it to ${remote} and track ${remote}/${head}?`, confirmLabel: "Publish" });
    if (!ok) return false;
    return this.network("Publishing", (r, signal, timeoutMs) => r.pushSetUpstream(remote, head, { signal, timeoutMs }), `Published ${head}`);
  }

  // Stash

  async stashPush(): Promise<void> {
    const message = await this.ui.prompt({ title: "Stash Changes", message: this.settings.showUntracked ? "Stash all changes, including untracked files." : "Stash all changes to tracked files.", placeholder: "Message (optional)" });
    if (message === undefined) return;
    await this.act("Stash", (r) => r.stashPush(message.trim(), this.settings.showUntracked));
  }

  stashApply(ref: string) {
    return this.act("Apply stash", (r) => r.stashApply(ref));
  }

  stashPop(ref: string) {
    return this.act("Pop stash", (r) => r.stashPop(ref));
  }

  async stashDrop(ref: string): Promise<void> {
    if (!(await this.confirm(`Drop ${ref}?`, "The stashed changes will be lost.", "Drop"))) return;
    await this.act("Drop stash", (r) => r.stashDrop(ref));
  }
}

function lastLine(text: string): string {
  const lines = text.split("\n").map((l) => l.trim()).filter(Boolean);
  return lines[lines.length - 1] ?? "";
}

export function asGitError(e: unknown): GitError {
  if (e instanceof GitError) return e;
  const code = (e as { code?: unknown } | null)?.code;
  const message = e instanceof Error ? e.message : String(e);
  if (code === "cancelled") return new GitError("cancelled", "Cancelled.");
  return new GitError("failed", message);
}
