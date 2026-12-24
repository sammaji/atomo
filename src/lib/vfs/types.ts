// Mirrors src-tauri/src/vfs/types.rs and uri.rs. Field names must match the
// Rust `#[serde(rename_all = "camelCase")]` serialization exactly.

/** Canonical form: `scheme://authority/path`, e.g. `file:///Users/x/doc.md`. */
export type VfsUri = string & { readonly __vfs: unique symbol };

export type FileType = "file" | "directory" | "symlink";

export interface Stat {
  fileType: FileType;
  size: number;
  modifiedMs: number | null;
  createdMs: number | null;
  readonly: boolean;
  symlinkTarget: string | null;
}

export interface DirEntry {
  uri: VfsUri;
  name: string;
  fileType: FileType;
  size: number;
  modifiedMs: number | null;
  hidden: boolean;
  mime: string | null;
}

export interface ProviderCaps {
  read: boolean;
  write: boolean;
  watch: boolean;
  trash: boolean;
  copyWithin: boolean;
  caseSensitive: boolean;
}

export interface WriteOpts {
  overwrite: boolean;
  createParents: boolean;
}

export interface DeleteOpts {
  recursive: boolean;
  useTrash: boolean;
}

export interface CopyOpts {
  overwrite: boolean;
}

export interface ListOpts {
  includeHidden: boolean;
}

export type FsEventKind = "created" | "modified" | "removed" | "renamed" | "overflow";

export interface FsEvent {
  kind: FsEventKind;
  uri: VfsUri;
  renamedTo: VfsUri | null;
}

export interface OpProgress {
  opId: string;
  doneBytes: number;
  totalBytes: number;
  doneFiles: number;
  totalFiles: number;
  current: VfsUri | null;
}

export type VfsErrorCode =
  | "notFound"
  | "alreadyExists"
  | "permissionDenied"
  | "notADirectory"
  | "isADirectory"
  | "directoryNotEmpty"
  | "invalidUri"
  | "invalidTarget"
  | "noProvider"
  | "notSupported"
  | "cancelled"
  | "tooLarge"
  | "io"
  | "provider";

export interface VfsErrorPayload {
  code: VfsErrorCode;
  message: string;
  uri?: VfsUri;
}

export interface PerSourceResult {
  source: VfsUri;
  ok: boolean;
  error?: VfsErrorPayload;
}

/** Percent-decoded scheme/authority/segments; only what the UI needs. */
export interface ParsedUri {
  scheme: string;
  authority: string;
  segments: string[];
}

const URI_PATTERN = /^([a-z][a-z0-9+-]*):\/\/([^/]*)(\/.*)?$/;

export function parseUri(uri: VfsUri): ParsedUri {
  const match = URI_PATTERN.exec(uri);
  if (!match) {
    throw new Error(`invalid VfsUri: ${uri}`);
  }
  const [, scheme, authority, pathRaw] = match;
  const body = (pathRaw ?? "/").replace(/^\/+/, "").replace(/\/+$/, "");
  const segments = body.length === 0 ? [] : body.split("/").map((s) => decodeURIComponent(s));
  return { scheme, authority, segments };
}

/** Mirrors the Rust encoder: unreserved chars plus ':' (Windows drive letters) are left bare. */
function encodeSegment(segment: string): string {
  return encodeURIComponent(segment).replace(/%3A/gi, ":");
}

function buildUri(scheme: string, authority: string, segments: string[]): VfsUri {
  return `${scheme}://${authority}/${segments.map(encodeSegment).join("/")}` as VfsUri;
}

export function joinUri(uri: VfsUri, segment: string): VfsUri {
  if (segment.length === 0 || segment.includes("/") || segment === "." || segment === "..") {
    throw new Error(`invalid path segment: ${segment}`);
  }
  const { scheme, authority, segments } = parseUri(uri);
  return buildUri(scheme, authority, [...segments, segment]);
}

export function parentUri(uri: VfsUri): VfsUri | null {
  const { scheme, authority, segments } = parseUri(uri);
  if (segments.length === 0) {
    return null;
  }
  return buildUri(scheme, authority, segments.slice(0, -1));
}

export function uriName(uri: VfsUri): string | null {
  const { segments } = parseUri(uri);
  return segments.length === 0 ? null : segments[segments.length - 1];
}

/** Builds a `file://` VfsUri from a plain OS path string (e.g. user prompt input). */
export function uriFromPathString(path: string): VfsUri {
  const segments = path.replace(/\\/g, "/").split("/").filter(Boolean);
  return buildUri("file", "", segments);
}
