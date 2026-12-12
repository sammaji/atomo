// Finder's rename field: the name is selected without its extension, so
// typing replaces the stem and keeps `.txt`. Folders and dotfiles select all.

export function renameSelection(name: string, isDirectory: boolean): [number, number] {
  if (isDirectory) return [0, name.length];
  const dot = name.lastIndexOf(".");
  return dot > 0 ? [0, dot] : [0, name.length];
}

/** The committed text as a rename (pasted newlines dropped); null = nothing to do. */
export function renameTarget(oldName: string, typed: string | undefined): string | null {
  if (typed === undefined) return null;
  const name = typed.replace(/[\r\n]+/g, "");
  // Like Finder, clearing the field keeps the old name.
  if (name === oldName || name.trim() === "") return null;
  return name;
}
