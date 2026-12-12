// URI helpers for navigation and breadcrumbs. Canonicalization
// belongs to the VFS; these only join, split and display hierarchical URIs.
//
// Container URIs (`zip:file:///a/b.zip!/docs/x.md`) are navigable
// trees too: the inner path follows the last `!/`, and the outer part is a
// URI of its own (possibly another container). These rules mirror
// `atomo_vfs::uri` (`split_container`, `parent`, `segments`), which encodes
// `!` inside names so the separator is unambiguous.

const SCHEME = /^([a-z][a-z0-9+.-]*):/i;

export interface ContainerParts {
  /** The container scheme (`zip`). */
  scheme: string;
  /** The container file's URI (`file:///a/b.zip`). */
  outer: string;
  /** The `/`-separated inner path, still encoded (`/docs/x.md`, `/` at the root). */
  inner: string;
}

/** Split `scheme:outer!/inner`; null for anything that isn't a container URI. */
export function splitContainer(uri: string): ContainerParts | null {
  const m = SCHEME.exec(uri);
  if (!m) return null;
  const rest = uri.slice(m[0].length);
  if (rest.startsWith("/")) return null; // `scheme:/…` and `scheme://…` are plain trees
  const at = rest.lastIndexOf("!/");
  if (at < 0) return null;
  const outer = rest.slice(0, at);
  if (!SCHEME.test(outer)) return null;
  const inner = rest.slice(at + 1).replace(/[?#].*$/, "");
  return { scheme: m[1]!.toLowerCase(), outer, inner };
}

function containerUri(c: ContainerParts, segments: string[], trailingSlash: boolean): string {
  const path = segments.length ? `/${segments.join("/")}${trailingSlash ? "/" : ""}` : "/";
  return `${c.scheme}:${c.outer}!${path}`;
}

function innerSegments(inner: string): string[] {
  return inner.split("/").filter((s) => s && s !== ".");
}

/** A name as one encoded path segment (`!` too, so it never forms the `!/` separator). */
function encodeSegment(name: string): string {
  return encodeURIComponent(name).replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);
}

/** True for `scheme://authority/path`, `scheme:/path` and container URIs (navigable trees). */
export function isHierarchical(uri: string): boolean {
  return /^[a-z][a-z0-9+.-]*:\/\//i.test(uri) || /^[a-z][a-z0-9+.-]*:\/[^/]/i.test(uri) || splitContainer(uri) !== null;
}

export function scheme(uri: string): string {
  const m = /^([a-z][a-z0-9+.-]*):/i.exec(uri);
  return m ? m[1]!.toLowerCase() : "";
}

function withSlash(uri: string): string {
  const q = uri.search(/[?#]/);
  const base = q >= 0 ? uri.slice(0, q) : uri;
  return base.endsWith("/") ? base : `${base}/`;
}

/** URI of `name` inside the folder `base`, or null when `base` isn't hierarchical. */
export function childUri(base: string, name: string, isDirectory = false): string | null {
  const c = splitContainer(base);
  if (c) return containerUri(c, [...innerSegments(c.inner), encodeSegment(name)], isDirectory);
  if (!isHierarchical(base)) return null;
  try {
    return new URL(`${encodeURIComponent(name)}${isDirectory ? "/" : ""}`, withSlash(base)).href;
  } catch {
    return null;
  }
}

/** Enclosing folder, or null at a root or for non-hierarchical URIs. */
export function parentUri(uri: string): string | null {
  const c = splitContainer(uri);
  if (c) {
    const segs = innerSegments(c.inner);
    // The parent of a container's root is the folder holding the container file.
    return segs.length ? containerUri(c, segs.slice(0, -1), true) : parentUri(c.outer);
  }
  if (!isHierarchical(uri)) return null;
  try {
    const u = new URL(uri);
    if (u.pathname === "/" || u.pathname === "" || /^\/[A-Za-z]:\/?$/.test(u.pathname)) return null;
    u.search = "";
    u.hash = "";
    return new URL(u.pathname.endsWith("/") ? ".." : ".", u).href;
  } catch {
    return null;
  }
}

/** Last path segment, decoded ("" at a root). */
export function basename(uri: string): string {
  const c = splitContainer(uri);
  if (c) {
    const last = innerSegments(c.inner).pop();
    // A container's root is named after its file (`b.zip`).
    return last ? safeDecode(last) : basename(c.outer);
  }
  try {
    const u = new URL(uri);
    const parts = u.pathname.split("/").filter(Boolean);
    const last = parts[parts.length - 1];
    return last ? decodeURIComponent(last) : "";
  } catch {
    return uri;
  }
}

/** What the location field shows: a path for `file:`, the URI otherwise. */
export function displayUri(uri: string): string {
  if (!uri.startsWith("file:")) return uri;
  try {
    const p = decodeURIComponent(new URL(uri).pathname);
    return /^\/[A-Za-z]:/.test(p) ? p.slice(1) : p;
  } catch {
    return uri;
  }
}

/** Parse what a user typed in the location field: a URI, an absolute path, or `~/…`. */
export function parseLocationInput(text: string, homeUri: string): string | null {
  const t = text.trim();
  if (!t) return null;
  if (/^[a-z][a-z0-9+.-]*:/i.test(t) && !/^[a-z]:[\\/]/i.test(t)) return t;
  if (t === "~" || t.startsWith("~/")) {
    const rest = t.slice(2);
    return rest ? new URL(rest.split("/").map(encodeURIComponent).join("/"), withSlash(homeUri)).href : homeUri;
  }
  const path = t.replace(/\\/g, "/");
  const abs = path.startsWith("/") ? path : `/${path}`;
  return `file://${abs.split("/").map(encodeURIComponent).join("/")}`;
}

export interface Crumb {
  label: string;
  uri: string;
}

/** Breadcrumb segments, root first. Non-hierarchical URIs are one crumb. */
export function breadcrumbs(uri: string, rootLabel?: string): Crumb[] {
  const c = splitContainer(uri);
  if (c) {
    // The outer path's crumbs, the container file as a folder, then the inner path.
    const crumbs = breadcrumbs(c.outer, rootLabel);
    const last = crumbs[crumbs.length - 1];
    if (last) last.uri = containerUri(c, [], false);
    const segs = innerSegments(c.inner);
    segs.forEach((s, i) => crumbs.push({ label: safeDecode(s), uri: containerUri(c, segs.slice(0, i + 1), true) }));
    return crumbs;
  }
  if (!isHierarchical(uri)) return [{ label: uri, uri }];
  let u: URL;
  try {
    u = new URL(uri);
  } catch {
    return [{ label: uri, uri }];
  }
  const origin = `${u.protocol}//${u.host}`;
  const parts = u.pathname.split("/").filter(Boolean);
  const crumbs: Crumb[] = [{ label: rootLabel ?? (u.protocol === "file:" ? "/" : u.host || u.protocol), uri: `${origin}/` }];
  let path = "";
  for (const p of parts) {
    path += `/${p}`;
    crumbs.push({ label: safeDecode(p), uri: `${origin}${path}/` });
  }
  return crumbs;
}

function safeDecode(s: string): string {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
}

/** Same location regardless of a trailing slash. */
export function sameLocation(a: string, b: string): boolean {
  const strip = (s: string) => (s.length > 1 && s.endsWith("/") ? s.slice(0, -1) : s);
  return strip(a) === strip(b);
}
