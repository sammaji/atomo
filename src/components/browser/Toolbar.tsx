interface ToolbarProps {
  selectionCount: number;
  onNewFolder: () => void;
  onDelete: () => void;
  onRename: () => void;
  onCopy: () => void;
  onMove: () => void;
  onRefresh: () => void;
}

export function Toolbar({
  selectionCount,
  onNewFolder,
  onDelete,
  onRename,
  onCopy,
  onMove,
  onRefresh,
}: ToolbarProps) {
  return (
    <div className="toolbar">
      <button onClick={onNewFolder}>New Folder</button>
      <button onClick={onDelete} disabled={selectionCount === 0}>
        Delete
      </button>
      <button onClick={onRename} disabled={selectionCount !== 1}>
        Rename
      </button>
      <button onClick={onCopy} disabled={selectionCount === 0}>
        Copy to…
      </button>
      <button onClick={onMove} disabled={selectionCount === 0}>
        Move to…
      </button>
      <button onClick={onRefresh}>Refresh</button>
    </div>
  );
}
