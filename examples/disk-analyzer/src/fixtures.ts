// Test trees shaped like `vfs.diskUsage` results.

import type { UsageNode } from "@atomo/sdk";
import { OTHER_NAME } from "./tree";

type Spec = { file: string; size: number } | { dir: string; children: Spec[]; own?: number; count?: number; size?: number } | { other: number; count: number };

/** Builds URIs from the names and sums sizes and counts like the scan does. */
export function usage(spec: Spec, base = "file:///"): UsageNode {
  if ("file" in spec) return { name: spec.file, uri: base + encodeURIComponent(spec.file), kind: "file", size: spec.size, count: 1, children: [] };
  if ("other" in spec) return { name: OTHER_NAME, uri: base.replace(/\/$/, ""), kind: "special", size: spec.other, count: spec.count, children: [] };
  const uri = spec.dir === "/" ? base : base + encodeURIComponent(spec.dir) + "/";
  const children = spec.children.map((c) => usage(c, uri));
  const size = spec.size ?? (spec.own ?? 0) + children.reduce((s, c) => s + c.size, 0);
  const count = spec.count ?? children.reduce((s, c) => s + c.count, 0);
  return { name: spec.dir, uri: uri.replace(/\/$/, "") || uri, kind: "directory", size, count, children };
}

/**
 * /home
 *   projects (app: node_modules 600 + src 40 + build 100; lib: target 300 + main.rs 10)
 *   media: movie.mp4 900, photo.jpg 50, song.mp3 30, (other) 20 in 15 items
 *   archive.zip 200
 *   deep: a folder past the depth limit (500 bytes in 40 items, no children)
 *   notes.md 5
 */
export function sampleTree(): UsageNode {
  return usage({
    dir: "home",
    children: [
      {
        dir: "projects",
        children: [
          {
            dir: "app",
            children: [
              { dir: "node_modules", children: [{ dir: "left-pad", children: [{ dir: "node_modules", children: [{ file: "x.js", size: 100 }] }, { file: "index.js", size: 500 }] }] },
              { dir: "src", children: [{ file: "main.ts", size: 40 }] },
              { dir: "build", children: [{ file: "out.js", size: 100 }] },
            ],
          },
          { dir: "lib", children: [{ dir: "target", children: [{ file: "lib.rlib", size: 300 }] }, { file: "main.rs", size: 10 }] },
        ],
      },
      { dir: "media", children: [{ file: "movie.mp4", size: 900 }, { file: "photo.jpg", size: 50 }, { file: "song.mp3", size: 30 }, { other: 20, count: 15 }] },
      { file: "archive.zip", size: 200 },
      { dir: "deep", children: [], size: 500, count: 40 },
      { file: "notes.md", size: 5 },
    ],
  });
}
