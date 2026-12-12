// Which images the webview decodes itself. Everything else (camera
// RAW, PSD, HEIC off macOS, TIFF off WebKit, oversized files) is shown as the
// 1024px thumbnail, which `atomo.thumbnails` decodes out of the shell.
// An `<img>` that fails at runtime falls back the same way.

import { extension } from "@atomo/sdk";

/** The capability URL serves at most this much to a request without Range. */
export const MAX_WHOLE_BYTES = 32 * 1024 * 1024;

const NEVER = new Set(["psd", "cr2", "cr3", "nef", "arw", "dng", "raf", "orf", "rw2", "jxl"]);
/** WebKit (WKWebView on macOS) only: Chromium (WebView2) and WebKitGTK builds lack these decoders. */
const WEBKIT_MAC = new Set(["heic", "heif", "tif", "tiff"]);
/** Not in WebKitGTK builds we target (2.36+). */
const NOT_LINUX = new Set(["avif"]);

/** `platform` is `ctx.env.platform` (`macos`, `windows`, `linux`, …). */
export function decodesNatively(name: string, size: number, platform: string): boolean {
  if (size > MAX_WHOLE_BYTES) return false;
  const ext = extension(name);
  if (NEVER.has(ext)) return false;
  if (WEBKIT_MAC.has(ext)) return platform === "macos";
  if (NOT_LINUX.has(ext)) return platform !== "linux";
  return true;
}

/** "4032 × 3024" */
export function formatDimensions(width: number, height: number): string {
  return `${width.toLocaleString()} × ${height.toLocaleString()}`;
}
