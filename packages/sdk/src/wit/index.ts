// Generated from `wit/` by `cargo test -p atomo-wit-ts`. Do not edit.
//
// The public plugin API's types (WIT packages 0.x, "proposed") as they
// travel over the SDK's JSON transport. Conventions:
// - one file and namespace per package (`wit.core`), one `namespace` per
//   interface (`wit.core.types.Entry`);
// - type names PascalCase; fields, functions, parameters and flags camelCase;
// - record → interface; enum → union of its case names as written in WIT;
// - variant → `{ tag: "case-name"; val: T }` (no `val` without payload);
// - flags → `{ name?: boolean }`; option<T> → `T | undefined`;
// - result<T, E> → `Result<T, E>`; list<u8> → `Uint8Array`; list<T> → `T[]`;
// - every integer (u64/s64 included) and float → `number`: values travel as
//   JSON, so 64-bit integers are exact only up to 2^53;
// - resource → an opaque `ResourceHandle` (methods in `<Name>Methods`,
//   constructor and statics in `<Name>Statics`); own/borrow → the handle;
// - an interface's functions → `interface <InterfaceName>`.

/** `result<T, E>` of WIT. */
export type Result<T, E> = { tag: "ok"; val: T } | { tag: "err"; val: E };

/** An opaque handle to a WIT resource owned by the other side. */
export type ResourceHandle<Name extends string> = { readonly __resource: Name };

export type * as core from "./core";
export type * as host from "./host";
export type * as vfs from "./vfs";
export type * as thumbnails from "./thumbnails";
