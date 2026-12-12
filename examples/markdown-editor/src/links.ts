// What a link in the preview points at. The preview never navigates by
// itself (`Markdown` only reports the clicked `href`), so the plugin decides:
// web addresses, headings in this document, other Markdown files next to it,
// or other files.

import { basename, childUri, extension, parentUri } from "@atomo/sdk";

export type LinkTarget =
  | { kind: "web"; url: string }
  | { kind: "heading"; fragment: string }
  | { kind: "markdown"; uri: string; name: string }
  | { kind: "file"; uri: string; name: string; folder: boolean }
  | { kind: "unsupported"; href: string };

export const MARKDOWN_EXTENSIONS: readonly string[] = ["md", "markdown", "mdown", "mkd", "mdx"];

export function isMarkdownName(name: string): boolean {
  return MARKDOWN_EXTENSIONS.includes(extension(name));
}

const SCHEME = /^[a-z][a-z0-9+.-]*:/i;

/** Resolve `href` from a document at `documentUri`. */
export function classifyLink(href: string, documentUri: string): LinkTarget {
  const h = href.trim();
  if (/^(https?:\/\/|mailto:)/i.test(h)) return { kind: "web", url: h };
  if (h.startsWith("#")) return { kind: "heading", fragment: safeDecode(h.slice(1)) };
  if (h === "" || SCHEME.test(h) || h.startsWith("//")) return { kind: "unsupported", href };
  const path = h.replace(/[?#].*$/, "");
  const uri = resolvePath(path, documentUri);
  if (!uri) return { kind: "unsupported", href };
  const folder = path.endsWith("/");
  const name = basename(uri);
  if (!folder && isMarkdownName(name)) return { kind: "markdown", uri, name };
  return { kind: "file", uri, name, folder };
}

function safeDecode(s: string): string {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
}

/**
 * `path` relative to the document's folder (or, starting with `/`, to the
 * root of its location), segment by segment so `..` cannot climb above the
 * root and names are encoded the way the file system's URIs are.
 */
function resolvePath(path: string, documentUri: string): string | null {
  let at = parentUri(documentUri);
  if (!at) return null;
  if (path.startsWith("/")) {
    for (let up = parentUri(at); up; up = parentUri(at)) at = up;
  }
  const segments = path.split("/");
  for (let i = 0; i < segments.length; i++) {
    const segment = safeDecode(segments[i]!);
    const last = i === segments.length - 1;
    if (segment === "" || segment === ".") continue;
    if (segment === "..") {
      at = parentUri(at) ?? at;
      continue;
    }
    const next = childUri(at, segment, !last);
    if (!next) return null;
    at = next;
  }
  return at;
}
