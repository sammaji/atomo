// Generated from `wit/` by `cargo test -p atomo-wit-ts`. Do not edit.
// atomo:vfs@0.2.0 ("proposed")
// File-system providers and containers. Version 0.x is "proposed".

import type { ResourceHandle, Result } from "./index";
import type * as core from "./core";
import type * as host from "./host";

/**
 * A container format browsable as a folder: `zip:<outer>!/<inner>`.
 *
 * The host resolves the outer URI and hands `open` a random-access blob of
 * the container file; the provider never gets a path. Inner paths are
 * `/`-separated, absolute within the container (`/` is the root), and
 * already validated by the VFS; names the provider returns are validated
 * again (Zip Slip, reserved names: such entries are dropped).
 */
export declare namespace container {
  export type Entry = core.types.Entry;
  export type FsError = core.types.FsError;
  export type Blob = host.blobs.Blob;
  /** A listing in progress. */
  export type Entries = ResourceHandle<"atomo:vfs/container.entries">;
  export interface EntriesMethods {
    /** Up to `max` more entries; an empty list means the listing is done. */
    next(max: number): Result<Entry[], FsError>;
  }
  export type Archive = ResourceHandle<"atomo:vfs/container.archive">;
  export interface ArchiveMethods {
    list(innerDir: string): Result<Entries, FsError>;
    stat(innerPath: string): Result<Entry, FsError>;
    /**
     * Up to `len` bytes of the inner file at `offset`; fewer at the end,
     * empty at or past it.
     */
    read(innerPath: string, offset: number, len: number): Result<Uint8Array, FsError>;
  }
  /** The functions of `atomo:vfs/container`. */
  export interface Container {
    /** Open a container. The archive owns the blob of the outer file. */
    open(outer: Blob): Result<Archive, FsError>;
  }
}

/**
 * A file-system provider for the URI scheme the plugin contributes to
 * `atomo.vfs/providers` (`gdrive://…`): listing, thumbnails, previews and
 * copies of its files then work like local ones.
 *
 * - **State**: the host runs one instance per plugin and calls it one call
 *   at a time, so the provider may keep caches (folder IDs, listings)
 *   between calls. A trap or a missed deadline discards the instance; the
 *   next call starts a fresh one, and open listings and writers of the old
 *   one fail.
 * - **URIs** are canonical and of the provider's own scheme; path segments
 *   are percent-encoded. Names the provider returns are validated by the
 *   host (entries with invalid names are dropped).
 * - **Optional operations**: `write`, `create-dir` and `delete` are called
 *   only when `capabilities` includes `write`, `rename` only with `rename`;
 *   otherwise return `unsupported`.
 */
export declare namespace provider {
  export type Uri = core.types.Uri;
  export type Entry = core.types.Entry;
  export type FsError = core.types.FsError;
  export interface ProviderCaps {
    /** `write`, `create-dir` and `delete`. */
    write?: boolean;
    rename?: boolean;
    /** Reads at an offset are cheap (no streaming from the start). */
    randomAccess?: boolean;
    /** Names differing only in case are the same entry. */
    caseInsensitive?: boolean;
  }
  /** What `write` does when the target exists. */
  export type WriteMode = "create-new" | "overwrite";
  /** A listing in progress. */
  export type Entries = ResourceHandle<"atomo:vfs/provider.entries">;
  export interface EntriesMethods {
    /** Up to `max` more entries; an empty list means the listing is done. */
    next(max: number): Result<Entry[], FsError>;
  }
  /** A write in progress: nothing is visible at the target before `commit`. */
  export type Writer = ResourceHandle<"atomo:vfs/provider.writer">;
  export interface WriterMethods {
    /** Append `data` to what was written so far. */
    write(data: Uint8Array): Result<void, FsError>;
    /** Make the content visible at the target; returns its entry. */
    commit(): Result<Entry, FsError>;
    /** Discard what was written; the target is untouched. */
    abort(): void;
  }
  /** The functions of `atomo:vfs/provider`. */
  export interface Provider {
    /** Asked once per instance. */
    capabilities(): ProviderCaps;
    /**
     * Metadata of `target` itself (its name is the last path segment, empty
     * for the root).
     */
    stat(target: Uri): Result<Entry, FsError>;
    list(dir: Uri): Result<Entries, FsError>;
    /** Up to `len` bytes at `offset`; fewer at the end, empty at or past it. */
    read(target: Uri, offset: number, len: number): Result<Uint8Array, FsError>;
    /** Start writing `target` (its parent exists). */
    write(target: Uri, mode: WriteMode): Result<Writer, FsError>;
    /** Create one directory (`already-exists` if the name is taken). */
    createDir(target: Uri): Result<Entry, FsError>;
    /**
     * Rename or move within the provider; returns the target's entry. Without
     * `overwrite`, an existing target fails `already-exists`.
     */
    rename(source: Uri, target: Uri, overwrite: boolean): Result<Entry, FsError>;
    /** Delete permanently; a non-empty directory needs `recursive`. */
    delete(target: Uri, recursive: boolean): Result<void, FsError>;
  }
}

// world container-provider
//   Worlds are permission sets: exactly the imports a plugin type may
//   use. No WASI filesystem, preopens or sockets.
//   import atomo:host/log@0.2.0
//   import atomo:core/types@0.1.0
//   import atomo:host/blobs@0.2.0
//   export atomo:vfs/container@0.2.0

// world vfs-provider
//   A networked provider: logging, its own settings, brokered HTTPS to its
//   consented hosts, and OAuth tokens of its own sign-in providers.
//   import atomo:host/log@0.2.0
//   import atomo:host/settings@0.2.0
//   import atomo:host/http@0.2.0
//   import atomo:host/auth@0.2.0
//   import atomo:core/types@0.1.0
//   export atomo:vfs/provider@0.2.0
