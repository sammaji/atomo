// Word and character counts of the Markdown source. Markup characters (`#`,
// `*`, `>`…) are not letters, so they don't count as words; link addresses and
// code do, as they are part of the text.

export interface TextStats {
  words: number;
  /** Unicode code points, line breaks excluded. */
  characters: number;
  lines: number;
}

// Chinese and Japanese are written without spaces: count each ideograph or
// kana as a word, the way word processors do.
const WORD = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]|[\p{L}\p{N}\p{M}]+(?:['’\-_.][\p{L}\p{N}\p{M}]+)*/gu;

export function textStats(text: string): TextStats {
  let words = 0;
  for (const _ of text.matchAll(WORD)) words++;
  let characters = 0;
  for (const c of text) if (c !== "\n" && c !== "\r") characters++;
  return { words, characters, lines: text === "" ? 0 : text.split("\n").length };
}

const count = (n: number, one: string, many: string) => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;

export function formatStats(stats: TextStats): string {
  return `${count(stats.words, "word", "words")} · ${count(stats.characters, "character", "characters")}`;
}
