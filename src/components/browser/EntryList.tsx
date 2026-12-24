import type { DirEntry } from "../../lib/vfs";

function formatSize(entry: DirEntry): string {
  if (entry.fileType === "directory") return "";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let size = entry.size;
  let unit = 0;
  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024;
    unit += 1;
  }
  return `${size.toFixed(unit === 0 ? 0 : 1)} ${units[unit]}`;
}

function formatModified(entry: DirEntry): string {
  if (entry.modifiedMs == null) return "";
  return new Date(entry.modifiedMs).toLocaleString();
}

function icon(entry: DirEntry): string {
  if (entry.fileType === "directory") return "📁";
  if (entry.fileType === "symlink") return "🔗";
  return "📄";
}

interface EntryListProps {
  entries: DirEntry[];
  selected: Set<string>;
  onSelect: (entry: DirEntry, additive: boolean) => void;
  onOpen: (entry: DirEntry) => void;
}

export function EntryList({ entries, selected, onSelect, onOpen }: EntryListProps) {
  const sorted = [...entries].sort((a, b) => {
    if (a.fileType === "directory" && b.fileType !== "directory") return -1;
    if (a.fileType !== "directory" && b.fileType === "directory") return 1;
    return a.name.localeCompare(b.name);
  });

  if (sorted.length === 0) {
    return <div className="empty-state">This folder is empty.</div>;
  }

  return (
    <table className="entry-list">
      <thead>
        <tr>
          <th></th>
          <th>Name</th>
          <th>Size</th>
          <th>Modified</th>
        </tr>
      </thead>
      <tbody>
        {sorted.map((entry) => (
          <tr
            key={entry.uri}
            className={selected.has(entry.uri) ? "selected" : ""}
            onClick={(e) => onSelect(entry, e.metaKey || e.ctrlKey)}
            onDoubleClick={() => onOpen(entry)}
          >
            <td>{icon(entry)}</td>
            <td className={entry.hidden ? "hidden-entry" : ""}>{entry.name}</td>
            <td>{formatSize(entry)}</td>
            <td>{formatModified(entry)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
