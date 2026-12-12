# Graphite (example plugin)

`example.graphite` is a tab for working with stacked branches and pull requests through the
[Graphite CLI](https://graphite.com/docs) (`gt`). It is an example and is not shipped with Atomo.
It's built the same way as the [Git example](../git): a sandboxed frontend that uses only
`@atomo/sdk` and `@atomo/ui`, opened on a folder with "Open in Graphite", that runs programs
through `ctx.exec` under a standing `exec` permission. This one asks to run two programs, `gt` and
`git`.

## Build, test and load

```sh
pnpm --dir examples/graphite typecheck
pnpm --dir examples/graphite test     # unit tests + end-to-end tests against real gt and git
pnpm --dir examples/graphite build    # → frontend/index.js

atomo --dev-plugins examples/graphite    # or: ATOMO_DEV_PLUGINS=examples/graphite pnpm dev
```

It needs `gt` on your `PATH` (`brew install withgraphite/tap/graphite` or
`npm install -g @withgraphite/graphite-cli`). To submit and sync, sign the CLI in once from a
terminal (`gt auth --token …`, with a token from <https://app.graphite.com/settings/cli>).

The plugin stays off until you approve its `exec` permission. Atomo asks at startup, or click
**Graphite (example)** under **Extensions** in the sidebar and choose **Allow**. Then open a folder inside a repository
in Graphite: click **Graphite** under **Extensions** in the sidebar or right-click an empty area of
the listing (the folder you are in), right-click a folder (that folder), or use the command palette
(**Graphite: Open in Graphite**).

Open it on the repository's top-level folder. gt keeps its PR cache in `.git/`, and the plugin
can only read files inside the folder you opened it on, so PR status isn't shown when you open it
on a subfolder. Everything else works the same.

## Permissions

| Permission | Why |
|---|---|
| `exec` for `gt` and `git` (standing, required) | "Runs the Graphite CLI (gt) and git in the repositories you open". gt makes every change; git only reads (branches, status, commits, diffs) and marks conflicted files resolved. |
| `location:read`, `location:write`, `selection:read`, `selection:write` (intent, on "Open in Graphite") | The command receives the folder you selected or the folder you are in, and the tab keeps access to it. The exec API only starts programs in a folder the plugin may read. |

gt runs with your authority and your Graphite login, so Submit pushes and opens PRs as you.

## What's in the tab

- **Toolbar**: the current branch and its parent, Refresh, Down and Up (check out the parent or
  child), Sync…, Submit…, Restack and Undo.
- **Stacks**: every branch gt tracks, as a tree under trunk. Each branch shows its PR number and
  status (Draft, In review, Approved, Changes requested, Merged, Closed) and whether it needs a
  restack.
- **Not in Graphite**: local branches gt doesn't track. Select one to check it out or **Track…** it
  on a parent.
- **Changes**: the working tree's changed, new and conflicted files. Select one to see its diff
  against HEAD.
- **Change box**: a commit message, an optional branch name and Stage all:
  - **Create** makes a new branch on top of the current one with the changes (`gt create`). The
    branch is named after the message unless you give a name;
  - **Amend** amends the current branch's commit (`gt modify`), keeping its message when the box
    is empty. Branches above it are restacked;
  - **Commit** adds a new commit to the current branch (`gt modify --commit`).
- **Branch details** (the right side): the branch's PR (title, status, description, **Open** in the
  browser through `gt pr`), its parent, base, tip and upstream, its commits since its base, and its
  diff against its base: what the PR shows. Actions:
  - any branch: **Check Out**, **Submit…** (this branch and those below it), **Move…** (onto
    another branch, with the branches above it), **Delete**, and **Restack** when it needs one;
  - the current branch: also **Rename…**, **Squash** and **Fold into Parent**.
- **Conflicts**: when a restack stops on a conflict, a banner says so and the conflicted files are
  listed under Changes. Fix them in your editor, select each one and **Mark Resolved**, then
  **Continue**. **Abort** undoes the rebase.

Submit asks whether to include the branches above, open new PRs as drafts, or only update existing
PRs. New PRs get their title from the branch's first commit (the plugin never opens gt's editor).
Sync asks whether to delete branches whose PRs were merged or closed.

Every action refreshes the tab. The tab also refreshes each time it comes to the front. It doesn't
poll.

### Keyboard

These apply while the Graphite tab is in front and focus is not in a text field:

| Key | Action |
|---|---|
| `r` | Refresh |
| `c` | Create branch… (a dialog, with Insert) |
| `m` | Modify current branch… (amend or new commit) |
| `u` / `d` | Up / down the stack |
| `Shift+S` | Submit… |
| `y` | Sync… |
| `Shift+R` | Restack the current stack |

All of these, and **Undo**, are also commands in the palette (category "Graphite").

## Settings

| Setting | Default | |
|---|---|---|
| `example.graphite.confirmDestructive` | `true` | Ask before deleting or folding branches, aborting a restack and undoing |
| `example.graphite.maxDiffLines` | `3000` | Diff lines shown before the rest is summarised |
| `example.graphite.networkTimeoutSeconds` | `300` | Time limit for Submit and Sync |

## How it talks to gt

- **Never interactive.** Every gt call passes `--no-interactive` and `--cwd <top level>`. Anything
  gt would ask in a terminal is decided first, in the tab: the commit message is always given with
  `--message` (an amend without a new message passes the current one), Submit passes `--no-edit`,
  Delete passes `--force` after the plugin's own confirmation, Undo and Abort pass `--force`.
  Values are passed as `--option=value`, so one starting with `-` is never read as a flag.
- **Reading the stacks.** `gt state` gives the tracked branches as JSON: each one's parent, the
  parent commit it was stacked on (its base), and whether it needs a restack. `git for-each-ref`,
  `git status --porcelain=v2 -z` and `git log`/`git diff <base> <branch>` fill in the rest. PR
  status comes from `.graphite_pr_info`, the cache gt keeps in the git directory and refreshes on
  sync, submit and log. The plugin reads it through the VFS and never contacts Graphite or GitHub
  itself.
- **Errors.** gt prints its errors on stdout, prefixed with `ERROR:`. The plugin shows that line,
  with the rest of the output (minus gt's `tip:` paragraphs) below it. A missing login, a conflict
  and a timeout each get an explanation of what to do.
- **Conflicts.** A restack in progress is a detached HEAD with `REBASE_HEAD` set (git leaves
  `REBASE_HEAD` behind after a rebase finishes, so it isn't enough on its own).
- **Concurrency.** The exec API runs only a few programs per plugin at a time. All Graphite tabs
  share a limit of three.

## Limitations

- **Interactive gt commands** aren't offered: `split`, `absorb`, `reorder`, `modify --patch` and
  `create --patch` need gt's terminal UI. Stage hunks with the Git example, then Create or Amend
  with Stage all off.
- **PR metadata** (title, description, reviewers) is edited on Graphite's site; Submit leaves it as
  it is. **Open** goes there.
- **Credentials.** The exec API passes a minimal environment (`HOME` and `SSH_AUTH_SOCK` included).
  gt's own login is in `~/.config/graphite`, so it works. Pushing works with a credential helper
  (the macOS keychain, Git Credential Manager), a running SSH agent, or SSH keys without a
  passphrase. Anything that needs a prompt fails with an explanation instead of hanging.
- **Commit hooks** run as usual. A hook that needs a terminal will fail.
- Text fields are single-line, so commit messages are one line. Edit longer ones from a terminal.

## Layout

| Path | What |
|---|---|
| `atomo-plugin.json` | Manifest: the `exec` permission, commands, keybindings, the tab type, context-menu and sidebar items, settings |
| `src/index.tsx` | Activation: settings, the tab view, "Open in Graphite" and the keyboard commands |
| `src/open.ts` | Which folder "Open in Graphite" opens |
| `src/session.ts` | One tab's state and actions (UI-independent, tested against real gt) |
| `src/gt/commands.ts` | Argument lists for every gt and git call |
| `src/gt/parse.ts` | Parsers: `gt state`, the PR cache, `for-each-ref`, `log`, status v2 `-z` |
| `src/gt/stack.ts` | The stacks as a tree, and which branches a branch can move onto |
| `src/gt/repo.ts` | `GraphiteRepo` over any exec function; error classification |
| `src/ui/` | The tab's React views, the dialogs (Create, Modify, Submit, Sync) and formatting helpers |
| `test/` | Parser and stack tests, plus end-to-end tests (`*.e2e.test.ts`) that drive the session against temporary repositories with the real `gt`, through a `child_process` exec shim (`test/shim.ts`) and a throwaway `HOME`. They're skipped if `gt` or git is missing, and need no Graphite login. gt fetches feature flags in a detached background process, which can leave a small `atomo-gt-home-*` folder in the temp directory. |
