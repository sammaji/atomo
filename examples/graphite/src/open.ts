// Which folder "Open in Graphite" opens. Run from a folder's context menu the
// command receives the selected folder; from the empty area, the palette or
// the sidebar it receives the folder you are in.

export type OpenTarget = { ok: true; folder: string } | { ok: false; message: string };

export interface EntryKind {
  kind: string;
  linkToDir?: boolean;
}

export async function resolveOpenTarget(resources: readonly string[], stat: (uri: string) => Promise<EntryKind>): Promise<OpenTarget> {
  const [folder, ...rest] = resources;
  if (!folder) return { ok: false, message: "Open a folder first." };
  if (rest.length > 0) return { ok: false, message: "Select one folder, or nothing to use the folder you are in." };
  if (!folder.startsWith("file:")) return { ok: false, message: "Graphite works on local folders only." };
  try {
    const entry = await stat(folder);
    if (entry.kind !== "directory" && !entry.linkToDir) {
      return { ok: false, message: "Graphite opens on folders. Select a folder, or nothing to use the folder you are in." };
    }
  } catch {
    // The tab reports what is wrong with the folder (missing, not a repository).
  }
  return { ok: true, folder };
}
