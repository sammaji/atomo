# Google Drive (example plugin)

`example.gdrive` makes Google Drive browsable as a read-only folder at `gdrive:///`. It is an
example and is not shipped with Atomo. It shows how to write:

- a **WASM file-system provider** (`atomo:vfs/provider@0.2.0`, the `vfs-provider` world) that
  serves a URI scheme of its own. Listing, previews, thumbnails and copying files out work the
  same as for local files, because they all go through the VFS.
- **brokered HTTPS**: the component has no sockets. It calls `atomo:host/http`, and the host
  only allows hosts listed in the manifest's `net` permission that the user consented to.
- **OAuth sign-in** through `atomo.auth`. The manifest declares a Google provider under
  `atomo.auth/providers`, and the host runs the authorization-code + PKCE flow in the system
  browser and stores the tokens. The backend only asks `atomo:host/auth` for a current access
  token.
- **plugin settings**: the user's own OAuth client ID and secret, and how Google documents are
  exported.
- a small **sandboxed frontend** (`frontend-src/index.ts`) with commands to connect, open the
  drive and disconnect. The plugin's settings page already offers Sign In and Sign Out for any
  plugin that contributes `atomo.auth/providers`; the commands add a shortcut from the command
  palette and the sidebar. A WASM backend can't handle commands, so they live in the frontend.
- **sidebar rows** (`atomo.workbench/sidebarItems`) whose `when` clauses follow a context key
  the frontend sets (signed in or not).

## Layout

| Path | What |
|---|---|
| `atomo-plugin.json` | Manifest: the WASM backend, the `gdrive` scheme, the Google sign-in provider, settings, `net` hosts, commands, the sidebar rows |
| `guest/` | The provider crate, a cargo workspace of its own (not a member of the Atomo workspace) |
| `guest/src/drive.rs` | Path ↔ ID resolution, cached listings, reads and exports |
| `guest/src/api.rs` | Drive v3 calls: pagination, ranged downloads, retries |
| `guest/src/names.rs` | Valid, unique, stable display names |
| `guest/src/model.rs` | Drive files → entries (folders, files, Google documents, shortcuts) |
| `guest/src/errors.rs` | HTTP failures → file-system errors |
| `guest/src/host.rs` | The exported provider, over the host's HTTPS and sign-in |
| `guest/tests/` | The built component in a real kernel against a mock Drive API |
| `frontend-src/index.ts` | Commands: Connect, Open, Disconnect; the `signedIn` context key |
| `build.sh` | Builds `backend/gdrive.wasm` and `frontend/index.js` |

## Paths

Drive identifies items by ID, and names don't have to be unique, so paths are built from
display names:

```text
gdrive:///                                  My Drive, Shared with me, Shared drives
gdrive:///My%20Drive/Projects/plan.pdf      under your root folder
gdrive:///Shared%20with%20me/…              items others shared with you
gdrive:///Shared%20drives/Team/…            a shared drive, by name
```

- **Resolution.** Each path segment is looked up in its parent folder's listing. The listing is
  fetched whole (all pages, 1000 items per page) and cached for 30 seconds per instance.
  Browsing a folder always fetches it again. If a name isn't in the cached listing, the folder
  is fetched once more before the lookup fails with `not-found`.
- **Duplicates.** When several items in a folder have the same name, the oldest one (by
  creation time, then by ID) keeps the name. Each of the others gets ` ~` plus the first six
  characters of its ID, before the extension: `notes ~1a2b3c.txt`. The suffix comes from the
  item's own ID, so adding another duplicate never changes an existing path.
- **Invalid names.** `/` becomes `∕` and `\` becomes `⧵`, control characters are dropped, and
  an empty name or a name of `.` or `..` becomes `(untitled)`.
- **Google Docs, Sheets, Slides and Drawings** have no stored content, so they are shown as
  exports: `.docx`, `.xlsx`, `.pptx` and `.png`. Set `googleDocsAs` to `pdf` to export
  everything as `.pdf`. Drive knows no size for them, so they are reported without one (the
  host treats the size as unknown, and copies check the bytes actually read). The first read
  exports the document, and the result is cached for later ranged reads. Forms, Sites and other types that can't
  be downloaded are left out.
- **Shortcuts** stand for their target: a shortcut to a folder browses that folder, and a
  shortcut to a file reads that file.

Reads are ranged downloads (`alt=media` with a `Range` header), so previews and thumbnails
fetch only the bytes they need.

Errors:

| Google says | You get |
|---|---|
| 401 | `unavailable`, with a message telling you to sign in again |
| 403/429 rate limit | Two retries (0.5 s, then 1.5 s), then `busy` |
| 403, other reasons | `permission-denied` (`unsupported` for a file that can't be downloaded) |
| 404 | `not-found` |
| 5xx | Two retries, then `unavailable` |

## Make it work, step by step

1. **Build and load it.**

   ```sh
   rustup target add wasm32-wasip2
   examples/gdrive/build.sh                      # backend/gdrive.wasm + frontend/index.js

   pnpm --dir packages/shell build && cargo build --release -p atomo-app --features custom-protocol
   ./target/release/atomo --dev-plugins examples           # or --dev-plugins examples/gdrive
   ATOMO_DEV_PLUGINS=examples/gdrive ./target/release/atomo   # same, from the environment
   ```

2. **Approve its permissions.** The plugin stays off until you allow its network access to
   `www.googleapis.com`, `oauth2.googleapis.com` and `accounts.google.com`. Atomo asks at
   startup. If you chose **Later**, click **Google Drive (example)** under **Extensions** in
   the sidebar (it has a "Needs approval" badge) or the "needs approval" item in the status
   bar, and choose **Allow** (the button responds after a short moment). Its page in
   **Plugins** has the same **Allow** button.

3. **Create a Google OAuth client** in the [Google Cloud Console](https://console.cloud.google.com/):
   1. Create or pick a project.
   2. **APIs & Services → Library**: enable the **Google Drive API**.
   3. **APIs & Services → OAuth consent screen**: choose the **External** user type, fill in
      the app name and your email, and add your Google account as a **test user**. Scopes don't
      need to be added there; the plugin asks for `drive.readonly`, `openid` and `email` when
      you sign in.
   4. **APIs & Services → Credentials → Create credentials → OAuth client ID**, application
      type **Desktop app**. Keep its client ID and client secret.

4. **Enter the client in Settings.** Open **Settings** (⌘, or **Preferences: Settings** in the
   palette), choose **Google Drive (example)**, paste the **client ID** and **client secret**
   (`example.gdrive.clientId`, `example.gdrive.clientSecret`) and **Save**. Saving reloads the
   plugin.

5. **Sign in.** Choose **Sign In** on the same settings page, or **Extensions → Google Drive →
   Sign in…** in the sidebar, or **Google Drive: Connect** in the palette. The browser opens on
   Google's consent page; after you agree, Atomo opens `gdrive:///My%20Drive/`.

6. **Browse.** **Extensions → Google Drive** in the sidebar now lists **My Drive**, **Shared
   with me** and **Shared drives** (the sidebar checks the sign-in again when you move around;
   it follows within a few seconds of signing in on the settings page). You can also type
   `gdrive:///` in the location bar. **Sign Out** on the settings page (or **Google Drive:
   Disconnect**) revokes the sign-in.

Google requires the secret for desktop clients, but it isn't confidential. The sign-in is
protected by PKCE and a loopback redirect (`http://127.0.0.1:<random port>/callback`), which
Google allows for desktop clients without registering it. While the app is in "Testing", only
the test users you added can sign in, and Google expires their refresh tokens after 7 days.

The guest is its own cargo workspace. Its `.cargo/config.toml` shares the repository's
`target/`, so the integration test reuses the kernel and the runtime that are already built.

### In the sidebar

The plugin contributes one row to the sidebar's **Extensions** group
(`atomo.workbench/sidebarItems`): **Google Drive**, with **My Drive**, **Shared with me** and
**Shared drives** (`gdrive:///My%20Drive/`, `gdrive:///Shared%20with%20me/`,
`gdrive:///Shared%20drives/`) while you are signed in, and **Sign in…** (the Connect
command) while you are not. The frontend keeps the context key
`plugin.example.gdrive.signedIn` current for those `when` clauses. Because the plugin lists
`gdrive:` URIs there, Google Drive is not repeated under **Locations**.

## Tests

```sh
cd examples/gdrive/guest
cargo test --lib         # path ↔ ID resolution, duplicates, pagination, exports, error mapping
../build.sh backend && cargo test --test component
```

The component test loads `backend/gdrive.wasm` into a kernel with the VFS, sign-in, ops and the
WASM host. It points the plugin at a local mock of the Drive API through a setting
(`example.gdrive.apiBase`) and a `127.0.0.1` `net` host. Only the test's copy of the manifest
declares those two, so the real plugin reads that setting as unset and can only reach Google.
The test covers listings across pages, duplicate names, ranged reads, exports, shared drives,
documents reported without a size and exported only when read, the not-signed-in and
rejected-token paths, rate limits, copying folders and documents out through `atomo.ops`, and
the provider being reported as available and non-virtual (what the sidebar needs). It also runs the VFS conformance kit. Every case except the watch
bookkeeping needs write access, so those cases are reported as skipped.

## Limitations

- **Read-only.** Creating folders, uploading, renaming and trashing would need the `drive`
  scope and a writer (a resumable upload). They are not implemented: every write fails with
  `unsupported`.
- **One account.** There is one Google sign-in per Atomo profile, and `gdrive:///` has no
  authority part.
- **No change notifications.** Folders refresh when you open them again (`watch: none`). The
  instance keeps cached listings for 30 seconds.
- **Large folders.** Listing stops at 40 pages (40,000 items) with an error, because the host
  limits how many requests one call can make.
- **Documents.** Google documents show no size in listings or details. Google limits exports
  to 10 MB, and larger documents fail with an I/O error.
- **Names.** Names are only made valid under the rules every platform shares. On Windows the
  host still drops names it can't use, such as names containing `:` or `?`.
