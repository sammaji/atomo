// One Graphite tab's state and actions, independent of React: the view renders
// `state` and calls these methods; the keyboard commands call the same
// methods on the tab in front. Everything that asks the user something goes
// through `SessionUi`, so tests can drive a session against a real repository.

import { gt, type CreateOptions, type SubmitOptions } from "./gt/commands";
import type { Change, Commit } from "./gt/parse";
import { GraphiteError, GraphiteRepo, plainOutput, type Exec, type ReadFile, type RunOptions, type Snapshot } from "./gt/repo";
import { moveTargets, type StackNode } from "./gt/stack";

export interface GraphiteSettings {
  confirmDestructive: boolean;
  maxDiffLines: number;
  networkTimeoutSeconds: number;
}

export const DEFAULT_SETTINGS: GraphiteSettings = {
  confirmDestructive: true,
  maxDiffLines: 3000,
  networkTimeoutSeconds: 300,
};

export interface PickItem {
  id: string;
  label: string;
  description?: string;
}

export interface SessionUi {
  confirm(options: { title: string; message?: string; confirmLabel?: string; destructive?: boolean }): Promise<boolean>;
  prompt(options: { title: string; message?: string; value?: string; placeholder?: string }): Promise<string | undefined>;
  pick(title: string, items: readonly PickItem[]): Promise<string | undefined>;
  notify(options: { kind: "info" | "success" | "warning" | "error"; message: string; detail?: string }): void;
  /** Run a long task with a cancellable progress indicator. */
  progress<T>(title: string, task: (signal: AbortSignal) => Promise<T>): Promise<T>;
}

export type Selection = { type: "branch"; name: string } | { type: "file"; path: string };

export interface Detail {
  commits: Commit[];
  /** The branch's changes against its base, or the file's against HEAD. */
  diff: string;
  /** git's output passed the exec output cap. */
  capped: boolean;
}

export interface Draft {
  message: string;
  /** Branch name for Create; gt derives one from the message when empty. */
  name: string;
  /** Stage every change first. */
  all: boolean;
}

export interface SessionState {
  phase: "loading" | "ready" | "failed";
  failure: { kind: GraphiteError["kind"]; message: string } | null;
  root: string | null;
  snapshot: Snapshot | null;
  selection: Selection | null;
  detail: Detail | null;
  detailLoading: boolean;
  detailError: string | null;
  /** What a long action is doing, e.g. "Submitting". */
  busy: string | null;
  /** The last action's failure, shown above the panels until dismissed. */
  notice: { tone: "danger" | "warning"; title: string; detail: string } | null;
  draft: Draft;
}

const RECENT_COMMITS = 30;

export const AUTH_HINT = "Sign the Graphite CLI in from a terminal: create a token at https://app.graphite.com/settings/cli and run the `gt auth --token …` command it shows.";

export class GraphiteSession {
  private repo: GraphiteRepo | null = null;
  private listeners = new Set<() => void>();
  private detailToken = 0;
  private refreshing: Promise<void> | null = null;
  state: SessionState;

  constructor(
    private readonly exec: Exec,
    private readonly readFile: ReadFile,
    private readonly ui: SessionUi,
    private readonly settings: GraphiteSettings = DEFAULT_SETTINGS,
  ) {
    this.state = {
      phase: "loading",
      failure: null,
      root: null,
      snapshot: null,
      selection: null,
      detail: null,
      detailLoading: false,
      detailError: null,
      busy: null,
      notice: null,
      draft: { message: "", name: "", all: true },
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
      this.repo ??= await GraphiteRepo.open(this.exec, this.readFile);
      const snapshot = await this.repo.snapshot();
      this.set({ phase: "ready", failure: null, root: this.repo.root, snapshot, selection: this.keepSelection(snapshot) });
      await this.loadDetail(true);
    } catch (e) {
      const err = asGraphiteError(e);
      if (this.state.phase !== "ready" || err.kind === "notRepository" || err.kind === "gtMissing" || err.kind === "gitMissing") {
        this.repo = null;
        this.set({ phase: "failed", failure: { kind: err.kind, message: err.message } });
      } else this.fail("Could not refresh", err);
    }
  }

  /** The same item if it is still there, otherwise the current branch. */
  private keepSelection(snap: Snapshot): Selection | null {
    const sel = this.state.selection;
    if (sel?.type === "branch" && (snap.stacks.nodes.has(sel.name) || snap.stacks.untracked.some((b) => b.name === sel.name))) return sel;
    if (sel?.type === "file" && snap.tree.changes.some((c) => c.path === sel.path)) return sel;
    return snap.tree.head ? { type: "branch", name: snap.tree.head } : null;
  }

  async select(selection: Selection): Promise<void> {
    if (sameSelection(selection, this.state.selection) && this.state.detail) return;
    this.set({ selection });
    await this.loadDetail(false);
  }

  dismissNotice() {
    this.set({ notice: null });
  }

  setDraft(patch: Partial<Draft>) {
    this.set({ draft: { ...this.state.draft, ...patch } });
  }

  private async loadDetail(keep: boolean): Promise<void> {
    const repo = this.repo;
    const snap = this.state.snapshot;
    const sel = this.state.selection;
    const token = ++this.detailToken;
    if (!repo || !snap || !sel) {
      this.set({ detail: null, detailLoading: false, detailError: null });
      return;
    }
    this.set({ detailLoading: true, detailError: null, ...(keep ? {} : { detail: null }) });
    try {
      let detail: Detail;
      if (sel.type === "file") {
        const change = snap.tree.changes.find((c) => c.path === sel.path);
        const r = change ? await repo.fileDiff(change, snap.tree.oid !== null) : null;
        detail = { commits: [], diff: r?.stdout ?? "", capped: r?.truncated ?? false };
      } else {
        const node = snap.stacks.nodes.get(sel.name);
        if (node && !node.local) throw new GraphiteError("failed", `Graphite tracks “${sel.name}”, but the branch doesn't exist. Run Sync, or delete it.`);
        const base = node && !node.trunk ? (node.base ?? node.parent) : null;
        if (base) {
          const [commits, diff] = await Promise.all([repo.commits(base, sel.name), repo.diff(base, sel.name)]);
          detail = { commits, diff: diff.stdout, capped: diff.truncated };
        } else {
          // A trunk or an untracked branch: its recent history.
          detail = { commits: (await repo.commits(null, sel.name)).slice(0, RECENT_COMMITS), diff: "", capped: false };
        }
      }
      if (token !== this.detailToken) return;
      this.set({ detail, detailLoading: false });
    } catch (e) {
      if (token !== this.detailToken) return;
      this.set({ detail: null, detailLoading: false, detailError: asGraphiteError(e).message });
    }
  }

  // -------------------------------------------------------------------------
  // Actions. Each runs gt, reports a failure, then refreshes.

  private async act(title: string, task: (repo: GraphiteRepo) => Promise<unknown>): Promise<boolean> {
    const repo = this.repo;
    if (!repo || this.state.busy) return false;
    this.set({ busy: title, notice: null });
    let ok = true;
    try {
      await task(repo);
    } catch (e) {
      ok = false;
      const err = asGraphiteError(e);
      if (err.kind !== "cancelled") this.fail(`${title} failed`, err);
    } finally {
      this.set({ busy: null });
    }
    await this.refresh();
    return ok;
  }

  /** Submit and sync: under a cancellable progress notification with a time limit. */
  private async network(title: string, args: readonly string[], done: string): Promise<boolean> {
    const repo = this.repo;
    if (!repo || this.state.busy) return false;
    this.set({ busy: title, notice: null });
    const options = (signal: AbortSignal): RunOptions => ({ signal, timeoutMs: this.settings.networkTimeoutSeconds * 1000 });
    let ok = false;
    try {
      const r = await this.ui.progress(`${title}…`, (signal) => repo.gt(args, options(signal)));
      ok = true;
      this.ui.notify({ kind: "success", message: done, detail: lastLine(r.stdout || r.stderr) });
    } catch (e) {
      const err = asGraphiteError(e);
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

  private fail(title: string, e: unknown) {
    const err = asGraphiteError(e);
    const detail =
      err.kind === "auth"
        ? `${err.message}\n\n${AUTH_HINT}`
        : err.kind === "conflict"
          ? `${err.message}\n\nResolve the conflicted files in your editor, mark them resolved, then choose Continue. Or Abort to undo the rebase.`
          : err.kind === "timeout"
            ? `${err.message} Check your connection, or raise the timeout in the plugin's settings.`
            : err.output && err.output !== err.message
              ? `${err.message}\n\n${err.output}`
              : err.message;
    this.set({ notice: { tone: err.kind === "conflict" ? "warning" : "danger", title, detail } });
  }

  private async confirm(title: string, message: string, confirmLabel: string): Promise<boolean> {
    if (!this.settings.confirmDestructive) return true;
    return this.ui.confirm({ title, message, confirmLabel, destructive: true });
  }

  private node(name: string): StackNode | undefined {
    return this.state.snapshot?.stacks.nodes.get(name);
  }

  private get current(): string | null {
    return this.state.snapshot?.tree.head ?? null;
  }

  // Navigation

  checkout(name: string) {
    if (name === this.current) return Promise.resolve(true);
    return this.act(`Check out ${name}`, (r) => r.gt(gt.checkout(name)));
  }

  up() {
    return this.act("Up", (r) => r.gt(gt.up()));
  }

  down() {
    return this.act("Down", (r) => r.gt(gt.down()));
  }

  // Changes

  /** A new branch on top of the current one with the staged (or all) changes. */
  async create(options: CreateOptions): Promise<boolean> {
    const message = options.message.trim();
    const name = options.name?.trim();
    if (!message && !name) {
      this.set({ notice: { tone: "warning", title: "Nothing to name the branch after", detail: "Write a commit message, or a branch name for an empty branch." } });
      return false;
    }
    if (name?.startsWith("-")) {
      this.set({ notice: { tone: "warning", title: "Invalid branch name", detail: "Branch names can't start with “-”." } });
      return false;
    }
    const ok = await this.act("Create branch", (r) => r.gt(gt.create({ ...options, message, ...(name ? { name } : {}) })));
    if (ok) {
      this.setDraft({ message: "", name: "" });
      this.ui.notify({ kind: "success", message: `Created ${this.current ?? "branch"}`, detail: message });
    }
    return ok;
  }

  /** Amend the current branch (keeping its message unless one is given), or add a commit to it. */
  async modify(options: { message: string; all: boolean; newCommit: boolean }): Promise<boolean> {
    const repo = this.repo;
    if (!repo) return false;
    let message = options.message.trim();
    if (!message && options.newCommit) {
      this.set({ notice: { tone: "warning", title: "No commit message", detail: "Write a message for the new commit." } });
      return false;
    }
    if (!message) message = await repo.lastMessage().catch(() => "");
    if (!message) {
      this.set({ notice: { tone: "warning", title: "Nothing to amend", detail: "This branch has no commit yet: write a message to add one." } });
      return false;
    }
    const ok = await this.act(options.newCommit ? "Commit" : "Modify", (r) => r.gt(gt.modify({ message, all: options.all, newCommit: options.newCommit })));
    if (ok) this.setDraft({ message: "", name: "" });
    return ok;
  }

  // Stacks

  restack(branch?: string) {
    return this.act("Restack", (r) => r.gt(gt.restack(branch)));
  }

  async move(name: string): Promise<void> {
    const stacks = this.state.snapshot?.stacks;
    if (!stacks || !this.node(name) || this.node(name)!.trunk) return;
    const targets = moveTargets(stacks, name).map((t) => ({ id: t, label: t, description: stacks.nodes.get(t)?.trunk ? "trunk" : stacks.nodes.get(t)?.local?.subject }));
    if (!targets.length) {
      this.ui.notify({ kind: "info", message: `There is no other branch to move ${name} onto.` });
      return;
    }
    const onto = await this.ui.pick(`Move ${name} (and the branches above it) onto…`, targets);
    if (onto) await this.act("Move", (r) => r.gt(gt.move(name, onto)));
  }

  async track(name: string): Promise<void> {
    const stacks = this.state.snapshot?.stacks;
    if (!stacks) return;
    const parents = [...stacks.nodes.values()].map((n) => ({ id: n.name, label: n.name, description: n.trunk ? "trunk" : n.local?.subject }));
    const parent = await this.ui.pick(`Track ${name} on top of…`, parents);
    if (parent) await this.act("Track", (r) => r.gt(gt.track(name, parent)));
  }

  /** Rename the current branch. */
  async rename(): Promise<void> {
    const name = this.current;
    const node = name ? this.node(name) : undefined;
    if (!name || !node || node.trunk) return;
    const next = (await this.ui.prompt({ title: `Rename ${name}`, value: name, placeholder: "new-branch-name" }))?.trim();
    if (!next || next === name) return;
    if (next.startsWith("-")) {
      this.set({ notice: { tone: "warning", title: "Invalid branch name", detail: "Branch names can't start with “-”." } });
      return;
    }
    const openPr = node.pr?.state === "OPEN";
    if (openPr && !(await this.ui.confirm({ title: `Rename ${name}?`, message: `It has pull request #${node.pr!.number}. GitHub can't rename a PR's branch, so the PR is unlinked and the next submit opens a new one.`, confirmLabel: "Rename" }))) return;
    await this.act("Rename", (r) => r.gt(gt.rename(next, openPr)));
  }

  /** Fold the current branch into its parent. */
  async fold(): Promise<void> {
    const node = this.current ? this.node(this.current) : undefined;
    if (!node || node.trunk || !node.parent) return;
    if (!(await this.confirm(`Fold ${node.name} into ${node.parent}?`, `Its commits join ${node.parent}, ${node.name} is deleted, and the branches above it are restacked onto ${node.parent}.`, "Fold"))) return;
    await this.act("Fold", (r) => r.gt(gt.fold(false)));
  }

  /** Squash the current branch's commits into one. */
  squash() {
    return this.act("Squash", (r) => r.gt(gt.squash()));
  }

  async delete(name: string): Promise<void> {
    const node = this.node(name);
    if (!node || node.trunk) return;
    const pr = node.pr?.state === "OPEN" ? ` Its pull request #${node.pr.number} stays open on GitHub.` : "";
    if (!(await this.confirm(`Delete ${name}?`, `The branch is deleted locally even if it isn't merged, and the branches above it move onto ${node.parent ?? "its parent"}.${pr}`, "Delete"))) return;
    await this.act("Delete", (r) => r.gt(gt.delete(name)));
  }

  // Remote

  submit(options: SubmitOptions) {
    return this.network("Submitting", gt.submit(options), "Submitted");
  }

  sync(deleteMerged: boolean) {
    return this.network("Syncing", gt.sync(deleteMerged), "Synced");
  }

  openPr(name: string) {
    return this.act("Open pull request", (r) => r.gt(gt.pr(name)));
  }

  // Conflicts and undo

  markResolved(path: string) {
    return this.act("Mark resolved", (r) => r.markResolved(path));
  }

  continue() {
    return this.act("Continue", (r) => r.gt(gt.continue()));
  }

  async abort(): Promise<void> {
    if (!(await this.confirm("Abort the restack?", "The rebase in progress is undone, including conflicts you already resolved.", "Abort"))) return;
    await this.act("Abort", (r) => r.gt(gt.abort()));
  }

  async undo(): Promise<void> {
    if (!(await this.confirm("Undo the last Graphite command?", "Branches go back to where they were before it (local only; nothing on GitHub changes).", "Undo"))) return;
    await this.act("Undo", (r) => r.gt(gt.undo()));
  }
}

export function sameSelection(a: Selection | null, b: Selection | null): boolean {
  if (a?.type === "branch" && b?.type === "branch") return a.name === b.name;
  if (a?.type === "file" && b?.type === "file") return a.path === b.path;
  return a === b;
}

/** The change a file selection points at. */
export function changeFor(snap: Snapshot | null, sel: Selection | null): Change | null {
  if (sel?.type !== "file") return null;
  return snap?.tree.changes.find((c) => c.path === sel.path) ?? null;
}

/** The last line of what gt printed, tips left out. */
function lastLine(text: string): string {
  const lines = plainOutput(text)
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
  return lines[lines.length - 1] ?? "";
}

export function asGraphiteError(e: unknown): GraphiteError {
  if (e instanceof GraphiteError) return e;
  const code = (e as { code?: unknown } | null)?.code;
  if (code === "cancelled") return new GraphiteError("cancelled", "Cancelled.");
  return new GraphiteError("failed", e instanceof Error ? e.message : String(e));
}
