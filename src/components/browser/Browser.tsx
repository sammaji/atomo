import { useCallback, useEffect, useRef, useState } from "react";

import { Breadcrumbs } from "./Breadcrumbs";
import { EntryList } from "./EntryList";
import { ErrorBanners, type BannerError } from "./ErrorBanners";
import { ProgressBar } from "./ProgressBar";
import { Toolbar } from "./Toolbar";
import {
  type DirEntry,
  type OpProgress,
  type VfsUri,
  contentUrl,
  deleteMany,
  copy as vfsCopy,
  move as vfsMove,
  homeDir,
  joinUri,
  list,
  mkdir,
  onFsEvents,
  parentUri,
  rename,
  unwatch,
  uriFromPathString,
  VfsError,
  watch,
} from "../../lib/vfs";

let errorIdCounter = 0;

export function Browser() {
  const [currentDir, setCurrentDir] = useState<VfsUri | null>(null);
  const [entries, setEntries] = useState<DirEntry[]>([]);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [previewUri, setPreviewUri] = useState<VfsUri | null>(null);
  const [errors, setErrors] = useState<BannerError[]>([]);
  const [progress, setProgress] = useState<OpProgress | null>(null);
  const cancelRef = useRef<(() => void) | null>(null);

  const pushError = useCallback((code: string, message: string) => {
    errorIdCounter += 1;
    setErrors((prev) => [...prev, { id: String(errorIdCounter), code, message }]);
  }, []);

  const reportError = useCallback(
    (err: unknown) => {
      if (err instanceof VfsError) {
        pushError(err.code, err.message);
      } else {
        pushError("io", String(err));
      }
    },
    [pushError],
  );

  const dismissError = useCallback((id: string) => {
    setErrors((prev) => prev.filter((e) => e.id !== id));
  }, []);

  const refresh = useCallback(async () => {
    if (!currentDir) return;
    try {
      setEntries(await list(currentDir, { includeHidden: true }));
    } catch (err) {
      reportError(err);
    }
  }, [currentDir, reportError]);

  // Initial navigation to the home directory.
  useEffect(() => {
    homeDir().then(setCurrentDir).catch(reportError);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Load the listing whenever the current directory changes.
  useEffect(() => {
    setSelected(new Set());
    setPreviewUri(null);
    refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [currentDir]);

  // Watch the current directory and refresh on relevant fs events.
  useEffect(() => {
    if (!currentDir) return;
    let watchId: string | null = null;
    let debounceTimer: ReturnType<typeof setTimeout> | null = null;

    watch(currentDir, false)
      .then((id) => {
        watchId = id;
      })
      .catch(reportError);

    const unsubscribe = onFsEvents((events) => {
      const relevant = events.some(
        (e) =>
          e.kind === "overflow" ||
          parentUri(e.uri) === currentDir ||
          (e.renamedTo && parentUri(e.renamedTo) === currentDir),
      );
      if (relevant) {
        if (debounceTimer) clearTimeout(debounceTimer);
        debounceTimer = setTimeout(refresh, 150);
      }
    });

    return () => {
      unsubscribe();
      if (debounceTimer) clearTimeout(debounceTimer);
      if (watchId) unwatch(watchId).catch(() => {});
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [currentDir]);

  const selectedUris = Array.from(selected) as VfsUri[];

  function handleSelect(entry: DirEntry, additive: boolean) {
    setSelected((prev) => {
      const next = additive ? new Set(prev) : new Set<string>();
      if (additive && prev.has(entry.uri)) {
        next.delete(entry.uri);
      } else {
        next.add(entry.uri);
      }
      return next;
    });
  }

  function handleOpen(entry: DirEntry) {
    if (entry.fileType === "directory") {
      setCurrentDir(entry.uri);
    } else if (entry.mime?.startsWith("image/")) {
      setPreviewUri(entry.uri);
    }
  }

  async function handleNewFolder() {
    if (!currentDir) return;
    const name = window.prompt("New folder name:");
    if (!name) return;
    try {
      await mkdir(joinUri(currentDir, name));
      await refresh();
    } catch (err) {
      reportError(err);
    }
  }

  async function handleDelete() {
    if (selectedUris.length === 0) return;
    if (!window.confirm(`Move ${selectedUris.length} item(s) to trash?`)) return;
    const results = await deleteMany(selectedUris, { recursive: true, useTrash: true });
    for (const r of results) {
      if (!r.ok && r.error) pushError(r.error.code, `${r.source}: ${r.error.message}`);
    }
    setSelected(new Set());
    await refresh();
  }

  async function handleRename() {
    if (selectedUris.length !== 1 || !currentDir) return;
    const source = selectedUris[0];
    const currentName = entries.find((e) => e.uri === source)?.name ?? "";
    const name = window.prompt("Rename to:", currentName);
    if (!name || name === currentName) return;
    try {
      await rename(source, joinUri(currentDir, name), false);
      await refresh();
    } catch (err) {
      reportError(err);
    }
  }

  function runTransfer(kind: "copy" | "move") {
    if (selectedUris.length === 0) return;
    const destPath = window.prompt("Destination folder path:");
    if (!destPath) return;
    const destDir = uriFromPathString(destPath);
    const op = kind === "copy" ? vfsCopy : vfsMove;
    const handle = op(selectedUris, destDir, { overwrite: false }, setProgress);
    cancelRef.current = () => handle.cancel();
    handle.done
      .then((results) => {
        for (const r of results) {
          if (!r.ok && r.error) pushError(r.error.code, `${r.source}: ${r.error.message}`);
        }
      })
      .catch(reportError)
      .finally(() => {
        setProgress(null);
        cancelRef.current = null;
        setSelected(new Set());
        refresh();
      });
  }

  if (!currentDir) {
    return <div className="loading">Loading…</div>;
  }

  return (
    <div className="browser">
      <Toolbar
        selectionCount={selectedUris.length}
        onNewFolder={handleNewFolder}
        onDelete={handleDelete}
        onRename={handleRename}
        onCopy={() => runTransfer("copy")}
        onMove={() => runTransfer("move")}
        onRefresh={refresh}
      />
      <Breadcrumbs uri={currentDir} onNavigate={setCurrentDir} />
      <ErrorBanners errors={errors} onDismiss={dismissError} />
      {progress && (
        <ProgressBar progress={progress} onCancel={() => cancelRef.current?.()} />
      )}
      <div className="browser-body">
        <EntryList entries={entries} selected={selected} onSelect={handleSelect} onOpen={handleOpen} />
        {previewUri && (
          <div className="preview-pane">
            <button className="preview-close" onClick={() => setPreviewUri(null)}>
              × Close
            </button>
            <img src={contentUrl(previewUri)} alt={previewUri} />
          </div>
        )}
      </div>
    </div>
  );
}
