// Generated from `wit/` by `cargo test -p atomo-wit-ts`. Do not edit.
// atomo:core@0.1.0 ("proposed")
// Shared types of the public plugin API. Version 0.x is "proposed": shapes
// may change between minors until 1.0.

export declare namespace types {
  /** A canonical RFC 3986 URI. Plugins never see host paths. */
  export type Uri = string;
  /** Seconds and nanoseconds since the Unix epoch (UTC). */
  export interface Timestamp {
    seconds: number;
    nanos: number;
  }
  export type EntryKind = "file" | "directory" | "symlink" | "special";
  export interface EntryFlags {
    hidden?: boolean;
    readonly?: boolean;
    executable?: boolean;
    placeholder?: boolean;
  }
  /**
   * One resource's metadata, as listed or stat'ed. `name` is untrusted
   * when it comes from a plugin: the VFS validates it (Zip Slip).
   */
  export interface Entry {
    name: string;
    kind: EntryKind;
    flags: EntryFlags;
    size?: number | undefined;
    modified?: Timestamp | undefined;
    created?: Timestamp | undefined;
    /** Change identity (ETag, inode+mtime, CRC…): drives every cache. */
    version?: string | undefined;
    mime?: string | undefined;
    symlinkTarget?: string | undefined;
    /** Provider-specific key/value pairs. */
    extra: Array<[string, string]>;
  }
  /**
   * The closed VFS error model; hosts and plugins react to the case,
   * never to the message.
   */
  export type FsError =
    | { tag: "not-found" }
    | { tag: "already-exists" }
    | { tag: "permission-denied" }
    | { tag: "not-a-directory" }
    | { tag: "is-a-directory" }
    | { tag: "not-empty" }
    | { tag: "unsupported" }
    | { tag: "cancelled" }
    | { tag: "busy" }
    | { tag: "unavailable"; val: string }
    | { tag: "io"; val: string };
}
