// Extension → coarse type group: the zero-cost first tier of type detection.
// `atomo.types` refines it (`types.detect`); views and when-clauses
// use this when the backend has not answered yet.

export type MimeGroup = "folder" | "image" | "video" | "audio" | "archive" | "code" | "document" | "text" | "font" | "application" | "other";

const GROUPS: Record<Exclude<MimeGroup, "folder" | "other">, string> = {
  image: "jpg jpeg png gif webp avif heic heif tif tiff bmp svg ico raw cr2 cr3 nef arw dng psd jxl",
  video: "mp4 m4v mov avi mkv webm wmv flv mpg mpeg 3gp",
  audio: "mp3 m4a aac flac wav ogg opus aiff aif wma mid midi",
  archive: "zip tar gz tgz bz2 xz 7z rar zst dmg iso jar",
  code: "js mjs cjs ts tsx jsx rs py rb go java kt c h cc cpp hpp cs swift m sh zsh bash fish ps1 php lua sql html htm css scss less vue svelte json yaml yml toml xml ini lock gradle dart ex exs erl hs ml scala clj r jl zig nim wasm",
  document: "pdf doc docx odt rtf pages xls xlsx ods csv numbers ppt pptx odp key epub",
  text: "txt md markdown log rst tex org",
  font: "ttf otf woff woff2",
  application: "app exe msi deb rpm apk pkg appimage",
};

const BY_EXT = new Map<string, MimeGroup>();
for (const [group, exts] of Object.entries(GROUPS)) {
  for (const e of exts.split(" ")) BY_EXT.set(e, group as MimeGroup);
}

export function extension(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

export function mimeGroupOf(name: string, kind: "file" | "directory" | "symlink" | "special"): MimeGroup {
  if (kind === "directory") return "folder";
  return BY_EXT.get(extension(name)) ?? "other";
}

/** `image/jpeg` → `image`; families the UI cares about. */
export function mimeGroupOfMime(mime: string): MimeGroup {
  const [top, sub = ""] = mime.toLowerCase().split("/");
  if (top === "inode" && sub === "directory") return "folder";
  if (top === "image" || top === "video" || top === "audio" || top === "font") return top;
  if (top === "text") return /x-|javascript|css|html|xml/.test(sub) ? "code" : "text";
  if (/zip|tar|gzip|x-7z|rar|bzip|xz|zstd|compressed/.test(sub)) return "archive";
  if (/pdf|msword|officedocument|opendocument|rtf|epub/.test(sub)) return "document";
  if (/json|javascript|xml|wasm|x-sh/.test(sub)) return "code";
  return top === "application" ? "application" : "other";
}

/** Human kind label for list views ("Folder", "PNG image", …). */
export function kindLabel(name: string, kind: "file" | "directory" | "symlink" | "special"): string {
  if (kind === "directory") return "Folder";
  if (kind === "symlink") return "Alias";
  if (kind === "special") return "Special file";
  const ext = extension(name);
  if (!ext) return "Document";
  const group = BY_EXT.get(ext);
  const noun = group === "image" ? "image" : group === "video" ? "video" : group === "audio" ? "audio" : group === "archive" ? "archive" : "file";
  return `${ext.toUpperCase()} ${noun}`;
}

const UNITS = ["bytes", "KB", "MB", "GB", "TB", "PB"];

/** Decimal units like Finder: 1 KB = 1000 bytes. */
export function formatSize(bytes: number): string {
  if (!Number.isFinite(bytes)) return "";
  if (bytes < 1000) return `${bytes} ${bytes === 1 ? "byte" : "bytes"}`;
  let v = bytes;
  let u = 0;
  while (v >= 1000 && u < UNITS.length - 1) {
    v /= 1000;
    u++;
  }
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${UNITS[u]}`;
}
