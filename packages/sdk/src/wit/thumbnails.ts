// Generated from `wit/` by `cargo test -p atomo-wit-ts`. Do not edit.
// atomo:thumbnails@0.1.0 ("proposed")
// Thumbnail generators. Version 0.x is "proposed".

import type { Result } from "./index";
import type * as core from "./core";
import type * as host from "./host";

export declare namespace generator {
  export type Entry = core.types.Entry;
  export type Blob = host.blobs.Blob;
  export type ImageFormat = "png" | "webp" | "jpeg" | "rgba8";
  /** Fit the result into `max-width`×`max-height` device pixels. */
  export interface Request {
    item: Entry;
    maxWidth: number;
    maxHeight: number;
    scale: number;
  }
  /** `rgba8`: `data` is `width * height * 4` bytes, row-major, straight alpha. */
  export interface Image {
    width: number;
    height: number;
    format: ImageFormat;
    data: Uint8Array;
  }
  export type ThumbnailError =
    /** Not this generator's format: the next ranked generator is tried. */
    | { tag: "unsupported-format" }
    | { tag: "corrupt"; val: string }
    | { tag: "too-large" }
    | { tag: "cancelled" };
  /** The functions of `atomo:thumbnails/generator`. */
  export interface Generator {
    /**
     * Pure: the same content gives the same image. `content` is valid for
     * this call only.
     */
    generate(req: Request, content: Blob): Result<Image, ThumbnailError>;
  }
}

// world thumbnailer
//   The whole permission set of a thumbnailer: logging (and the blob it is
//   handed). No fs, no net, no clock beyond what WASI std needs.
//   import atomo:host/log@0.1.0
//   import atomo:core/types@0.1.0
//   import atomo:host/blobs@0.1.0
//   export atomo:thumbnails/generator@0.1.0
