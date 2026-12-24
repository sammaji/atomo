import { Channel, invoke } from "@tauri-apps/api/core";

import type {
  CopyOpts,
  DeleteOpts,
  DirEntry,
  ListOpts,
  OpProgress,
  PerSourceResult,
  Stat,
  VfsErrorCode,
  VfsErrorPayload,
  VfsUri,
  WriteOpts,
} from "./types";

export class VfsError extends Error {
  code: VfsErrorCode;
  uri?: VfsUri;

  constructor(payload: VfsErrorPayload) {
    super(payload.message);
    this.name = "VfsError";
    this.code = payload.code;
    this.uri = payload.uri;
  }
}

function toVfsError(err: unknown): VfsError {
  if (err instanceof VfsError) {
    return err;
  }
  if (typeof err === "object" && err !== null && "code" in err && "message" in err) {
    return new VfsError(err as VfsErrorPayload);
  }
  return new VfsError({ code: "io", message: String(err) });
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (err) {
    throw toVfsError(err);
  }
}

export function stat(uri: VfsUri): Promise<Stat> {
  return call("vfs_stat", { uri });
}

export function list(uri: VfsUri, opts?: ListOpts): Promise<DirEntry[]> {
  return call("vfs_list", { uri, opts });
}

export async function readBytes(
  uri: VfsUri,
  range?: [number, number],
  maxSize?: number,
): Promise<Uint8Array> {
  const bytes = await call<number[]>("vfs_read", { uri, range, maxSize });
  return new Uint8Array(bytes);
}

export function writeBytes(uri: VfsUri, data: Uint8Array, opts?: WriteOpts): Promise<void> {
  return call("vfs_write", { uri, data: Array.from(data), opts });
}

export function mkdir(uri: VfsUri): Promise<void> {
  return call("vfs_mkdir", { uri });
}

export function deleteMany(uris: VfsUri[], opts?: DeleteOpts): Promise<PerSourceResult[]> {
  return call("vfs_delete", { uris, opts, opId: crypto.randomUUID() });
}

export function rename(from: VfsUri, to: VfsUri, overwrite: boolean): Promise<void> {
  return call("vfs_rename", { from, to, overwrite });
}

export interface OpHandle {
  opId: string;
  done: Promise<PerSourceResult[]>;
  cancel(): Promise<void>;
}

function runTransfer(
  cmd: "vfs_copy" | "vfs_move",
  sources: VfsUri[],
  destDir: VfsUri,
  opts: CopyOpts | undefined,
  onProgress?: (progress: OpProgress) => void,
): OpHandle {
  const opId = crypto.randomUUID();
  const channel = new Channel<OpProgress>(onProgress);
  const done = call<PerSourceResult[]>(cmd, {
    sources,
    destDir,
    opts,
    opId,
    onProgress: channel,
  });
  return { opId, done, cancel: () => cancelOp(opId) };
}

export function copy(
  sources: VfsUri[],
  destDir: VfsUri,
  opts?: CopyOpts,
  onProgress?: (progress: OpProgress) => void,
): OpHandle {
  return runTransfer("vfs_copy", sources, destDir, opts, onProgress);
}

export function move(
  sources: VfsUri[],
  destDir: VfsUri,
  opts?: CopyOpts,
  onProgress?: (progress: OpProgress) => void,
): OpHandle {
  return runTransfer("vfs_move", sources, destDir, opts, onProgress);
}

export function cancelOp(opId: string): Promise<void> {
  return call("vfs_cancel_op", { opId });
}

export function watch(uri: VfsUri, recursive: boolean): Promise<string> {
  return call("vfs_watch", { uri, recursive });
}

export function unwatch(watchId: string): Promise<void> {
  return call("vfs_unwatch", { watchId });
}

export function homeDir(): Promise<VfsUri> {
  return call("vfs_home_dir");
}

/**
 * Builds the `vfs://` content URL for a uri. Request path is
 * `/<percent-encoded canonical VfsUri>`; the host differs per platform
 * (macOS/Linux use the scheme directly, Windows/Android route custom
 * protocols through `http://<scheme>.localhost/`) per Tauri's convention —
 * see src-tauri/src/ipc/mod.rs for the matching server-side parsing.
 */
export function contentUrl(uri: VfsUri): string {
  const encoded = encodeURIComponent(uri);
  const isHttpHost = navigator.userAgent.includes("Windows") || navigator.userAgent.includes("Android");
  return isHttpHost ? `http://vfs.localhost/${encoded}` : `vfs://localhost/${encoded}`;
}
