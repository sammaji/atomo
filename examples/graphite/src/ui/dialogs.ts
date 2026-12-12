// The dialogs behind Create, Modify, Submit and Sync, shared by the tab's
// buttons and the keyboard commands.

import type { PluginContext } from "@atomo/sdk";
import type { GraphiteSession } from "../session";

/** Create a branch, starting from what is in the tab's change box. */
export async function createDialog(ctx: PluginContext, session: GraphiteSession) {
  const { message, name, all } = session.state.draft;
  const value = await ctx.ui.showForm<{ message?: string; name?: string; all?: boolean; insert?: boolean }>(
    {
      type: "object",
      properties: {
        message: { type: "string", title: "Commit message" },
        name: { type: "string", title: "Branch name", description: "Leave empty to name it after the message." },
        all: { type: "boolean", title: "Stage all changes, untracked files included" },
        insert: { type: "boolean", title: "Insert between the current branch and its child" },
      },
    },
    { title: `Create a branch on ${session.state.snapshot?.tree.head ?? "HEAD"}`, submitLabel: "Create", value: { message, name, all, insert: false } },
  );
  if (!value) return;
  session.setDraft({ message: value.message ?? "", name: value.name ?? "", all: value.all ?? false });
  await session.create({ message: value.message ?? "", name: value.name ?? "", all: value.all ?? false, insert: value.insert ?? false });
}

/** Amend the current branch or add a commit to it. */
export async function modifyDialog(ctx: PluginContext, session: GraphiteSession) {
  const { message, all } = session.state.draft;
  const value = await ctx.ui.showForm<{ message?: string; all?: boolean; newCommit?: boolean }>(
    {
      type: "object",
      properties: {
        message: { type: "string", title: "Commit message", description: "Leave empty to keep the current message when amending." },
        all: { type: "boolean", title: "Stage all changes, untracked files included" },
        newCommit: { type: "boolean", title: "Add a new commit instead of amending" },
      },
    },
    { title: `Modify ${session.state.snapshot?.tree.head ?? "the current branch"}`, submitLabel: "Modify", value: { message, all, newCommit: false } },
  );
  if (!value) return;
  await session.modify({ message: value.message ?? "", all: value.all ?? false, newCommit: value.newCommit ?? false });
}

/** Submit `branch` (default: the current one) and the branches below it. */
export async function submitDialog(ctx: PluginContext, session: GraphiteSession, branch?: string) {
  const name = branch ?? session.state.snapshot?.tree.head;
  if (!name) return;
  const value = await ctx.ui.showForm<{ stack?: boolean; draft?: boolean; updateOnly?: boolean }>(
    {
      type: "object",
      properties: {
        stack: { type: "boolean", title: "Include the branches above it" },
        draft: { type: "boolean", title: "Open new pull requests as drafts" },
        updateOnly: { type: "boolean", title: "Only update branches that already have a pull request" },
      },
    },
    {
      title: `Submit ${name}`,
      description: "Pushes the branch and everything below it, and opens or updates a pull request for each. New PRs are titled after their first commit.",
      submitLabel: "Submit",
      value: { stack: true, draft: false, updateOnly: false },
    },
  );
  if (!value) return;
  await session.submit({ ...(branch ? { branch } : {}), stack: value.stack ?? false, draft: value.draft ?? false, updateOnly: value.updateOnly ?? false });
}

export async function syncDialog(ctx: PluginContext, session: GraphiteSession) {
  const value = await ctx.ui.showForm<{ deleteMerged?: boolean }>(
    {
      type: "object",
      properties: {
        deleteMerged: { type: "boolean", title: "Delete branches whose pull requests were merged or closed" },
      },
    },
    { title: "Sync", description: "Pulls trunk, updates branches that changed on the remote, refreshes PR status and restacks what can be restacked without conflicts.", submitLabel: "Sync", value: { deleteMerged: false } },
  );
  if (!value) return;
  await session.sync(value.deleteMerged ?? false);
}
