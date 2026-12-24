import type { OpProgress } from "../../lib/vfs";

interface ProgressBarProps {
  progress: OpProgress;
  onCancel: () => void;
}

export function ProgressBar({ progress, onCancel }: ProgressBarProps) {
  const pct = progress.totalBytes > 0 ? Math.round((progress.doneBytes / progress.totalBytes) * 100) : 0;
  return (
    <div className="progress-row">
      <div className="progress-track">
        <div className="progress-fill" style={{ width: `${pct}%` }} />
      </div>
      <span>
        {progress.doneFiles}/{progress.totalFiles} files ({pct}%)
      </span>
      <button onClick={onCancel}>Cancel</button>
    </div>
  );
}
