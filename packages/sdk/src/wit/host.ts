// Generated from `wit/` by `cargo test -p atomo-wit-ts`. Do not edit.
// atomo:host@0.2.0 ("proposed")
// Host services worlds import. Version 0.x is "proposed".

import type { ResourceHandle, Result } from "./index";
import type * as core from "./core";

/**
 * OAuth access tokens for the providers the plugin declares in
 * `atomo.auth/providers`. Signing in is the user's act (the plugin's
 * frontend calls `auth.authorize` from a command the user ran); a backend
 * only asks for a current token, which the host refreshes when needed.
 */
export declare namespace auth {
  export type AuthError =
    /**
     * Nobody signed in to this provider, or the sign-in was revoked: ask
     * the user to sign in again.
     */
    | { tag: "not-signed-in" }
    /** The plugin declares no provider with this ID. */
    | { tag: "unknown-provider" }
    /** Refreshing failed (network, provider error, missing client ID…). */
    | { tag: "failed"; val: string };
  /** The functions of `atomo:host/auth`. */
  export interface Auth {
    /** A fresh access token (for an `authorization: Bearer …` header). */
    token(provider: string): Result<string, AuthError>;
  }
}

/**
 * Read-only, random-access content minted by the host: a
 * plugin can read exactly the one resource it was handed, never a path.
 *
 * Synchronous: `read-at` blocks the calling instance while the host fetches
 * the range.
 */
export declare namespace blobs {
  export type FsError = core.types.FsError;
  export type Blob = ResourceHandle<"atomo:host/blobs.blob">;
  export interface BlobMethods {
    /** Total size in bytes, when known. */
    size(): number | undefined;
    /**
     * Up to `len` bytes at `offset`; fewer at the end, empty at or past it.
     * The host caps `len` per call and the total bytes read per call, and
     * reads beyond the contribution's declared budget (`reads.prefixBytes`,
     * `maxSize`) fail with `permission-denied`.
     */
    readAt(offset: number, len: number): Result<Uint8Array, FsError>;
  }
}

/**
 * HTTPS requests to the hosts the plugin declares in its `net` permission
 * (`{ "id": "net", "hosts": ["www.googleapis.com", "*.example.com"] }`) and
 * the user consented to. The host checks every request and every redirect
 * hop, keeps no cookies, and caps sizes and time:
 *
 * - only `https://` URLs; at most 5 redirects, each re-checked; an
 *   `authorization` header is dropped when a redirect leaves the host;
 * - request and response bodies are capped (`too-large`);
 * - time spent waiting for the network does not count toward the plugin's
 *   call deadline, but a call still has a wall-clock limit (`timeout`).
 *
 * Synchronous: `fetch` blocks the instance until the whole response body
 * has arrived.
 */
export declare namespace http {
  export interface Request {
    /** `GET`, `HEAD`, `POST`, `PUT`, `PATCH` or `DELETE`. */
    method: string;
    /** An absolute `https://` URL. */
    url: string;
    /**
     * Hop-by-hop and framing headers (`host`, `content-length`,
     * `transfer-encoding`, `connection`…) are refused.
     */
    headers: Array<[string, string]>;
    body?: Uint8Array | undefined;
  }
  export interface Response {
    status: number;
    /** Names are lowercase. */
    headers: Array<[string, string]>;
    body: Uint8Array;
  }
  export type HttpError =
    /** Not `https://`, or a host the plugin may not reach. */
    | { tag: "denied"; val: string }
    /** A malformed URL, method or header. */
    | { tag: "invalid-request"; val: string }
    /** The request or response body exceeds the host's cap. */
    | { tag: "too-large" }
    | { tag: "timeout" }
    /** DNS, connection, TLS or protocol failure. */
    | { tag: "network"; val: string };
  /** The functions of `atomo:host/http`. */
  export interface Http {
    fetch(req: Request): Result<Response, HttpError>;
  }
}

/**
 * Structured logging into the plugin's own channel. Rate-limited
 * and truncated by the host.
 */
export declare namespace log {
  export type Level = "trace" | "debug" | "info" | "warn" | "error";
  /** The functions of `atomo:host/log`. */
  export interface Log {
    log(level: Level, message: string, fields: Array<[string, string]>): void;
  }
}

/**
 * The plugin's own settings (keys it declares under `contributes.settings`),
 * as JSON text: `"abc"`, `42`, `true`, `{…}`. Other plugins' settings read
 * as `none`, like unset keys without a default.
 */
export declare namespace settings {
  /** The functions of `atomo:host/settings`. */
  export interface Settings {
    get(key: string): string | undefined;
  }
}
