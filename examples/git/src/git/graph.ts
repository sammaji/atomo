// A compact commit graph: one text column per lane, enough to see where
// branches fork and merge in a list of commits in topological order.

export interface GraphInput {
  hash: string;
  parents: readonly string[];
}

const COMMIT = "●";
const MERGE = "◆";
const LINE = "│";
const JOIN = "╯";
const EMPTY = " ";

/**
 * One row of glyphs per commit. Lanes hold the commit each one is waiting
 * for; a commit takes the leftmost lane expecting it (or a free one), its
 * first parent continues that lane and further parents open new lanes.
 * Lanes that expect the same commit merge when it arrives.
 */
export function graphRows(commits: readonly GraphInput[], maxLanes = 8): string[] {
  const lanes: (string | null)[] = [];
  const rows: string[] = [];
  for (const c of commits) {
    let col = lanes.indexOf(c.hash);
    if (col < 0) {
      col = lanes.indexOf(null);
      if (col < 0) col = lanes.push(null) - 1;
    }
    const glyphs = lanes.map((l, i) => (i === col ? (c.parents.length > 1 ? MERGE : COMMIT) : l === c.hash ? JOIN : l ? LINE : EMPTY));
    if (col >= glyphs.length) glyphs.push(c.parents.length > 1 ? MERGE : COMMIT);
    // Other lanes that were waiting for this commit end here.
    for (let i = 0; i < lanes.length; i++) if (i !== col && lanes[i] === c.hash) lanes[i] = null;
    lanes[col] = c.parents[0] ?? null;
    for (const p of c.parents.slice(1)) {
      if (lanes.includes(p)) continue;
      const free = lanes.indexOf(null);
      if (free >= 0) lanes[free] = p;
      else lanes.push(p);
    }
    while (lanes.length > 0 && lanes[lanes.length - 1] === null) lanes.pop();
    const shown = glyphs.length > maxLanes ? [...glyphs.slice(0, maxLanes - 1), "…"] : glyphs;
    rows.push(shown.join("").replace(/\s+$/, ""));
  }
  return rows;
}
