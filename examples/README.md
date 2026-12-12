# Example plugins

Third-party-style plugins that exercise Atomo's plugin system. They are not shipped with
the app. Each one runs in the sandbox at the `dev` tier and uses only the public SDK.

| Plugin | Shows | Asks for |
|---|---|---|
| [`disk-analyzer`](disk-analyzer) | A plugin tab on the folder you are in, streaming `vfs.diskUsage`, ring chart and treemap, insights, clean-up through `atomo.ops.trash` | Read access to the folder (write for the clean-up tab), granted when you run its command |
| [`markdown-editor`](markdown-editor) | A plugin tab on one file: split editor and live preview, formatting, save with conflict detection, drafts | Read and write access to the file you open with it |
| [`git`](git) | A lazygit-style tab: status, stage/unstage hunks and lines, commit, branches, log, stash, fetch/pull/push | Running `git` (approved once), and access to the folder you open it on |
| [`graphite`](graphite) | Stacked branches and PRs with the Graphite CLI: the stacks as a tree with PR status, create/amend, restack with conflict handling, move, fold, rename, delete, submit and sync | Running `gt` and `git` (approved once), and access to the folder you open it on |
| [`gdrive`](gdrive) | A WASM file-system provider: `gdrive://` under Extensions in the sidebar, OAuth sign-in, brokered HTTPS, read-only browsing, previews and copy-out | Network access to Google's API hosts, and your own Google OAuth client in its settings |

## Build and load

```sh
pnpm install
pnpm --dir examples/disk-analyzer build
pnpm --dir examples/markdown-editor build
pnpm --dir examples/git build
pnpm --dir examples/graphite build    # needs the Graphite CLI (gt) at run time
examples/gdrive/build.sh              # needs: rustup target add wasm32-wasip2

atomo --dev-plugins examples          # or: ATOMO_DEV_PLUGINS=examples pnpm dev
```

Plugins that need standing permissions (`git` and `graphite` run programs, `gdrive` uses the network)
stay off until you approve them. Atomo asks at startup; if you choose **Later**, they wait
under **Extensions** in the sidebar with a "Needs approval" badge, and the status bar says
how many plugins need approval. Click either to review and **Allow**, or use their page in
Plugins.

Once enabled, each example adds a row to the sidebar's **Extensions** group: **Disk Analyzer**
(This Folder, Home Folder), **Google Drive** (My Drive, Shared with me, Shared drives, or
Sign in…), **Git** (Open in Git UI) and **Graphite** (the repository of the folder you are in).
Each folder's README covers its settings, permissions and limitations.
