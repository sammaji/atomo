// Fuzzy matching for the palette and quick picks: the query's characters must
// appear in order; contiguous runs, word starts and prefixes score higher.

export interface FuzzyMatch {
  score: number;
  /** Matched character indices in the target (for highlighting). */
  positions: number[];
}

function isWordStart(target: string, i: number): boolean {
  if (i === 0) return true;
  const prev = target[i - 1]!;
  const ch = target[i]!;
  if (/[\s\-_./:\\>]/.test(prev)) return true;
  return prev === prev.toLowerCase() && ch !== ch.toLowerCase(); // camelCase
}

/** null when `query` doesn't match `target`. Empty query matches everything with score 0. */
export function fuzzyScore(query: string, target: string): FuzzyMatch | null {
  const q = query.trim().toLowerCase();
  if (!q) return { score: 0, positions: [] };
  const t = target.toLowerCase();
  // Exact substring: best case, scored by position.
  const sub = t.indexOf(q);
  // Greedy subsequence that prefers word starts.
  const positions: number[] = [];
  let ti = 0;
  for (let qi = 0; qi < q.length; qi++) {
    const ch = q[qi]!;
    if (ch === " ") continue;
    let found = -1;
    // Look ahead for a word-start occurrence before settling for the next one.
    for (let j = ti; j < t.length; j++) {
      if (t[j] !== ch) continue;
      if (found < 0) found = j;
      if (isWordStart(target, j)) {
        // Only jump to a later word start when the previous char isn't contiguous.
        if (j === found || positions[positions.length - 1] !== found - 1) found = j;
        break;
      }
    }
    if (found < 0) return null;
    positions.push(found);
    ti = found + 1;
  }
  let score = 0;
  for (let i = 0; i < positions.length; i++) {
    const p = positions[i]!;
    score += 1;
    if (isWordStart(target, p)) score += 8;
    if (i > 0 && positions[i - 1] === p - 1) score += 5;
    if (i > 0) score -= Math.min(3, p - positions[i - 1]! - 1) * 0.5;
  }
  if (positions[0] === 0) score += 6;
  if (sub >= 0) {
    score += 10 - Math.min(sub, 8);
    if (sub === 0) score += 10;
  }
  score -= target.length * 0.02;
  return { score, positions };
}

/** Score against several fields (label first); the best wins, secondary fields count less. */
export function fuzzyBest(query: string, fields: ReadonlyArray<string | undefined>): FuzzyMatch | null {
  let best: FuzzyMatch | null = null;
  fields.forEach((f, i) => {
    if (!f) return;
    const m = fuzzyScore(query, f);
    if (!m) return;
    const scored = i === 0 ? m : { score: m.score - 6, positions: [] };
    if (!best || scored.score > best.score) best = scored;
  });
  return best;
}
