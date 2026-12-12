# Git (example plugin)

`example.git` is a lazygit-style Git UI that opens in a tab of its own. It is an example and is
not shipped with Atomo. It shows how to write:

- a **sandboxed frontend** (`frontend.runtime: "sandbox"`) that uses only `@atomo/sdk` and
  `@atomo/ui`;
- a **plugin tab on a resource**: "Open in Git UI" declares `location:read`/`write` and
  `selection:read`/`write`, so when you run it, it receives the folder you selected, or the
  folder you are in. It opens the tab with that folder as its `resource` (`access: "write"`),
  and the tab keeps access to the folder for as long as it is open;
- **menu items**: "Open in Git UI" in the folder's context menu and in a selected folder's
  context menu;
- **running a program** with `ctx.exec.run("git", args, { cwd, stdin, timeoutMs, signal })`
  under a standing `exec` permission for `git`;
- **keyboard shortcuts** for a plugin tab, using keybindings whose `when` clause only matches
  while that tab is in front;
- **plugin settings**.

## Build, test and load

```sh
pnpm --dir examples/git typecheck
pnpm --dir examples/git test        # unit tests + end-to-end tests against real git repos
pnpm --dir examples/git build       # → frontend/index.js

pnpm --dir packages/shell build && cargo build --release -p atomo-app --features custom-protocol
./target/release/atomo --dev-plugins examples      # or --dev-plugins examples/git
```

The plugin stays off until you approve its `exec` permission. Atomo asks at startup; if you
chose **Later**, click **Git (example)** under **Extensions** in the sidebar (it has a "Needs
approval" badge), or the "needs approval" item in the status bar, and choose **Allow**. You
can also allow it on its page in **Plugins**.

Then open **Open in Git UI** on a folder inside a repository:

- right-click an empty area of the listing (the folder you are in);
- right-click a folder in the listing (that folder);
- the command palette (**Git: Open in Git UI**: the selected folder, or the folder you are in).

## Permissions

| Permission | Why |
|---|---|
| `exec` for `git` (standing, required) | "Runs git in the repositories you open". Every action is a `git` call. |
| `location:read`, `location:write`, `selection:read`, `selection:write` (intent, on "Open in Git UI") | The command receives the folder you selected or the folder you are in, and the tab keeps access to it. The exec API only starts programs in a `file:` folder the plugin may read, so git runs there. |

Git runs with your authority. It operates on the whole repository that contains the folder
(every call passes `-C <top level>`), even when the folder is a subfolder of it. After a
restart the tab comes back without access, and the bar above it offers to grant access again.

## What's in the tab

- **Toolbar**: the current branch (or detached HEAD), upstream and ahead/behind counts,
  Refresh, Fetch, Pull, Push, New Branch and Stash.
- **Files**: conflicts, staged changes, changes and untracked files, as a flat list or a folder
  tree (the Folders switch). Select a file to see its diff. Double-click it or press Enter to
  stage or unstage it. Section buttons stage or unstage everything. Below the panels is the
  commit box: a summary, a description, an amend toggle (which loads the last commit's
  message), and Commit (or ⌘Enter).
- **Branches**: local and remote branches with their upstream, ahead/behind counts and tip
  subject. Selecting a branch shows its tip commit and the actions Switch To, New Branch From
  and Delete. Double-click or press Enter to switch. Switching to a remote branch creates a
  local tracking branch, or switches to the local one if it already exists.
- **Commits**: history from HEAD in topological order with a text graph (`●` commit, `◆`
  merge, `│` a lane, `╯` a lane ending), author and date. It loads in pages (Load More).
  Selecting a commit shows its details and diff, with New Branch Here and Check Out (detached).
- **Stash**: stash entries. Selecting one shows its diff and the actions Apply, Pop and Drop.
  Stash Changes asks for an optional message.
- **Diff**: a `DiffView`, unified or side by side. For a file it has hunk and line actions:
  - changes: Stage Hunk/Lines and Discard Hunk/Lines;
  - staged: Unstage Hunk/Lines;
  - untracked: Stage Hunk/Lines (the file is first added with `--intent-to-add`).

  Click a changed line to select it, shift-click to extend the selection, then use the line
  actions. Long diffs are cut at a hunk boundary (see the `maxDiffLines` setting); Show More
  doubles the limit.

Every action refreshes the tab afterwards. The tab also refreshes each time it comes to the
front. It doesn't poll.

### Keyboard

Plugin views are drawn by the host, so the shell's keybindings work there. These apply while
the Git tab is in front and focus is not in a text field:

| Key | Action |
|---|---|
| `r` | Refresh |
| `Space` | Stage or unstage the selected file (in a file list, `Space` selects; use `Enter`) |
| `a` / `Shift+A` | Stage all / unstage all |
| `c` | Commit… (a dialog prefilled from the commit box) |
| `⌘Enter` / `Ctrl+Enter` | Commit what's in the commit box (also works while typing) |
| `f` / `p` / `Shift+P` | Fetch / pull / push |
| `s` | Stash changes… |
| `n` | New branch… |
| `1`–`4` | Files, Branches, Commits, Stash |

All of these are also commands in the palette (category "Git").

## Settings

| Setting | Default | |
|---|---|---|
| `example.git.diffMode` | `unified` | Initial diff layout (`unified` or `split`) |
| `example.git.commitsPerPage` | `100` | Commits loaded per page |
| `example.git.confirmDestructive` | `true` | Ask before discarding, deleting files or branches, dropping stashes, aborting merges |
| `example.git.showUntracked` | `true` | List untracked files (and include them in stashes) |
| `example.git.fileTree` | `false` | Show changed files as a folder tree at first |
| `example.git.maxDiffLines` | `3000` | Diff lines shown before "Show More" |
| `example.git.networkTimeoutSeconds` | `120` | Time limit for fetch, pull and push |

## How it talks to git

- **No shell, only porcelain.** Every argument list comes from `src/git/commands.ts`. Paths
  always follow `--`. Commands that take paths add `--literal-pathspecs`, so `*.txt` or
  `:(glob)` in a file name are taken as file names. Refs and branch names follow
  `--end-of-options`. Commit messages and patches go through stdin. Output is read in
  machine-readable formats only: `status --porcelain=v2 -z --branch --show-stash`,
  `log`/`show` with NUL-separated `--format`s, `for-each-ref --format`,
  `stash list --format`, and plain unified diffs.
- **The same output whatever your config says.** Every call starts with `--no-pager
  --no-optional-locks -c color.ui=false -c core.quotepath=false -c core.editor=false`. A
  refresh never takes the index lock away from your own git, and nothing waits for an
  editor.
- **Hunks and lines.** `src/git/patch.ts` builds the patch for each direction: forward
  (`git apply --cached` to stage) or reverse (`git apply --cached --reverse` to unstage,
  `git apply --reverse` to discard). Lines you didn't choose stay untouched on the side the
  patch applies to. Partial patches of new or deleted files are rewritten as modifications.
  Every patch is checked with `--check` before it is applied, so a stale diff changes nothing.
  The line numbering matches `DiffView`'s parser, which the tests check.
- **Concurrency.** The exec API runs only a few programs per plugin at a time. All Git tabs
  share a limit of three.

## Robustness

- Not a repository, or git not installed (`not_found` from the exec API): a clear empty state
  with Try Again.
- A repository with no commits: an empty history, and unstaging uses `git rm --cached`.
- Detached HEAD: a banner offering to create a branch.
- Merges: conflicted files are listed first and marked. Each has Use Ours, Use Theirs and Mark
  Resolved, and a banner offers Abort Merge. A conflicted file's diff is shown against "ours"
  (`git diff --ours`), conflict markers included.
- Binary files: shown as binary in the diff and staged as whole files.
- Huge diffs: cut at a hunk boundary, plus a warning if git's output passed the exec API's
  16 MiB cap.
- Fetch, pull and push run under a cancellable progress notification with a timeout. They end
  with a success toast or an error banner. A push without an upstream offers to publish the
  branch (`push --set-upstream` to `origin`, or the only remote).

## Limitations

- **Credentials.** The exec API passes a minimal environment (`SSH_AUTH_SOCK` included, no
  `GIT_ASKPASS`) and git has no terminal. Fetch, pull and push therefore work with credential
  helpers (the macOS keychain, Git Credential Manager), a running SSH agent, and SSH keys
  without a passphrase. Anything that needs a prompt fails quickly with an explanation
  instead of hanging.
- **Commit hooks** run as usual. A hook that needs a terminal will fail.
- The commit description field is single-line. Use the `c` dialog or amend from a terminal
  for longer bodies. (Sandboxed text fields are single-line; a multi-line field would need
  `CodeEditor`.)
- Hunk and line actions don't apply to conflicted files, commits or stashes. Rebase,
  cherry-pick, tags, submodule updates and remote branch deletion are not offered.
- The graph is "lite": one column per lane, with no diagonal connectors.

## Layout

| Path | What |
|---|---|
| `atomo-plugin.json` | Manifest: the `exec` permission, commands, keybindings, the tab type, context-menu items, settings |
| `src/index.tsx` | Activation: settings, the tab view, "Open in Git UI" and the keyboard commands |
| `src/open.ts` | Which folder "Open in Git UI" opens |
| `src/session.ts` | One tab's state and actions (UI-independent, tested against real git) |
| `src/git/commands.ts` | Argument lists for every git call |
| `src/git/porcelain.ts` | Parsers: status v2 `-z`, log, show, branches, stashes |
| `src/git/patch.ts` | Diff parsing, hunk and line patches, truncation |
| `src/git/graph.ts` | The text commit graph |
| `src/git/repo.ts` | `GitRepo` over any exec function; error classification |
| `src/ui/` | The tab's React views (`@atomo/ui` components only) and formatting helpers |
| `test/` | Parser, patch, command and formatting tests, plus end-to-end tests (`*.e2e.test.ts`) that run the git layer and the session against temporary repositories through a `child_process` exec shim (`test/shim.ts`). They are skipped if git is missing. |
