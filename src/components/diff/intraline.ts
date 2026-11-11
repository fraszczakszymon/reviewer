/**
 * Intra-line (word-level) emphasis, as GitHub shows it: within a change block (a run of removed
 * lines followed by added lines), removed line i pairs with added line i, and the parts of a pair
 * that differ get a stronger background than the line's tint. Leftover lines of an uneven block
 * stay unpaired, and pairs that share too little stay plain whole-line tints, so unrelated
 * rewrites don't light up end to end.
 *
 * The diff is over tokens (runs of letters and digits, runs of whitespace, single punctuation
 * characters), so emphasis lands on whole words. It is a small LCS written here rather than a
 * dependency: lines are short and capped, the common ends are trimmed first, and owning the
 * tokenizer, the similarity measure and the gap merging keeps the result stable (jsdiff's word
 * tokenization changed across majors) and the bundle and lockfile untouched.
 *
 * Cost: pairing a display hunk is one pass over its line kinds (no string work), done the first
 * time one of its lines renders. A pair's diff runs the first time either of its lines renders.
 * Both are cached on the core's objects (`WeakMap`s keyed by the hunk's lines and by `DiffLine`),
 * so scrolling a long diff only pays for the pairs that come into view, once.
 *
 * Pairing follows the lines shown, so "Hide whitespace" (which changes the hunks) just works.
 * Rows mark only lines that read as a diff (the tree and top-to-bottom views, ⌥ peek): resulting
 * code of applied blocks and diff-of-diffs rows stay as they are.
 */
import type { DiffLine } from "../../lib/core";
import type { Token } from "./highlight";

/** A changed part of a line: `[start, end)` in `DiffLine.text`'s UTF-16 offsets. */
export type Range = readonly [start: number, end: number];

/** A highlighting token, or part of one, and whether it lies in a changed part of its line. */
export interface MarkedToken extends Token {
  changed: boolean;
}

/** A pair is marked only when at least this share of its non-whitespace text is common to both
 * lines (Dice coefficient: twice the shared characters over both lines' characters). */
export const MIN_SIMILARITY = 0.45;
/** Longer lines (minified code, data) stay plain, as they do for syntax highlighting. */
export const MAX_LINE_LENGTH = 1000;
/** Change blocks with more removed or added lines than this stay plain: pairing by position
 * means little there, and it bounds the work. */
export const MAX_BLOCK_LINES = 200;
/** Bounds one pair's diff: cells of the LCS table, after the common ends are trimmed. */
const MAX_DIFF_CELLS = 250_000;
/** An unchanged gap between two changes joins them when it is only whitespace, or at most this
 * long without letters or digits (`this.foo` → `self.bar` reads as one change, not two). */
const MAX_GAP = 1;

const TOKEN = /[\p{L}\p{M}\p{N}_]+|\s+|[^]/gu;
const WORD = /[\p{L}\p{N}]/u;
const WHITESPACE = /^\s*$/;

function tokenize(text: string): string[] {
  return text.match(TOKEN) ?? [];
}

function solidLength(token: string): number {
  return WHITESPACE.test(token) ? 0 : token.length;
}

/**
 * The pairs of a display hunk's lines, as `[removed, added]` indexes: in each change block, the
 * i-th removed line with the i-th added line. A block ends where the kind or `DiffLine.block`
 * changes.
 */
export function pairLines(lines: readonly DiffLine[]): [removed: number, added: number][] {
  const pairs: [number, number][] = [];
  let index = 0;
  while (index < lines.length) {
    if (lines[index].kind !== "removed") {
      index++;
      continue;
    }
    const block = lines[index].block;
    const removedStart = index;
    const runOf = (kind: DiffLine["kind"]) => {
      while (index < lines.length && lines[index].kind === kind && lines[index].block === block) {
        index++;
      }
    };
    runOf("removed");
    const addedStart = index;
    runOf("added");
    const removed = addedStart - removedStart;
    const added = index - addedStart;
    if (removed > MAX_BLOCK_LINES || added > MAX_BLOCK_LINES) continue;
    for (let offset = 0; offset < Math.min(removed, added); offset++) {
      pairs.push([removedStart + offset, addedStart + offset]);
    }
  }
  return pairs;
}

/** Per token of each side, 1 where it isn't part of the longest common token subsequence. Null
 * when the lines differ over too much to diff cheaply. */
function diffTokens(a: string[], b: string[]): { a: Uint8Array; b: Uint8Array } | null {
  const changedA = new Uint8Array(a.length);
  const changedB = new Uint8Array(b.length);
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  let endA = a.length;
  let endB = b.length;
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) {
    endA--;
    endB--;
  }
  const n = endA - start;
  const m = endB - start;
  if (n * m > MAX_DIFF_CELLS) return null;
  if (n === 0 || m === 0) {
    changedA.fill(1, start, endA);
    changedB.fill(1, start, endB);
    return { a: changedA, b: changedB };
  }
  // lcs[i * width + j]: the LCS length of a[start + i..endA) and b[start + j..endB).
  const width = m + 1;
  const lcs = new Uint16Array((n + 1) * width);
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      lcs[i * width + j] =
        a[start + i] === b[start + j]
          ? lcs[(i + 1) * width + j + 1] + 1
          : Math.max(lcs[(i + 1) * width + j], lcs[i * width + j + 1]);
    }
  }
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[start + i] === b[start + j]) {
      i++;
      j++;
    } else if (lcs[(i + 1) * width + j] >= lcs[i * width + j + 1]) {
      changedA[start + i++] = 1;
    } else {
      changedB[start + j++] = 1;
    }
  }
  changedA.fill(1, start + i, endA);
  changedB.fill(1, start + j, endB);
  return { a: changedA, b: changedB };
}

/** Unchanged tokens a changed run may slide over to join the run before it. */
const MAX_SLIDE = 2;

/**
 * The LCS matches equal tokens (often a space) as early as it can, which can split one insertion
 * in two: `{ a, b }` → `{ a, b, c }` reads `b[,] [c ]}`. Where the run's last tokens equal the
 * unchanged tokens just before it, the run slides back over them to join the run before (`b[, c]
 * }`); the side's unchanged tokens read the same either way.
 */
function slideTogether(tokens: string[], changed: Uint8Array): void {
  let previousEnd = -1;
  let index = 0;
  while (index < tokens.length) {
    if (!changed[index]) {
      index++;
      continue;
    }
    const start = index;
    while (index < tokens.length && changed[index]) index++;
    const end = index;
    const gap = start - previousEnd;
    let slides = previousEnd >= 0 && gap <= MAX_SLIDE && gap <= end - start;
    for (let offset = 0; slides && offset < gap; offset++) {
      slides = tokens[previousEnd + offset] === tokens[end - gap + offset];
    }
    if (slides) {
      changed.fill(1, previousEnd, start);
      changed.fill(0, end - gap, end);
      previousEnd = end - gap;
    } else {
      previousEnd = end;
    }
  }
}

/** The changed tokens of one side as character ranges, with small unchanged gaps joined. */
function toRanges(text: string, tokens: string[], changed: Uint8Array): Range[] {
  const ranges: [number, number][] = [];
  let offset = 0;
  tokens.forEach((token, index) => {
    const end = offset + token.length;
    if (changed[index]) {
      const last = ranges[ranges.length - 1];
      if (last && last[1] === offset) last[1] = end;
      else ranges.push([offset, end]);
    }
    offset = end;
  });
  const joined: [number, number][] = [];
  for (const range of ranges) {
    const last = joined[joined.length - 1];
    if (last) {
      const gap = text.slice(last[1], range[0]);
      if (WHITESPACE.test(gap) || (gap.length <= MAX_GAP && !WORD.test(gap))) {
        last[1] = range[1];
        continue;
      }
    }
    joined.push(range);
  }
  return joined;
}

/**
 * The changed parts of a removed line and the added line it pairs with, or null when the pair
 * stays plain: a line is too long, they share too little, or they differ over too much to diff.
 * A side with nothing changed (a pure insertion or deletion within the line) gets no ranges.
 */
export function changedRanges(
  removed: string,
  added: string,
): { removed: Range[]; added: Range[] } | null {
  if (removed.length > MAX_LINE_LENGTH || added.length > MAX_LINE_LENGTH) return null;
  const a = tokenize(removed);
  const b = tokenize(added);
  const diff = diffTokens(a, b);
  if (!diff) return null;
  let shared = 0;
  let total = 0;
  a.forEach((token, index) => {
    const length = solidLength(token);
    total += length;
    if (!diff.a[index]) shared += length;
  });
  for (const token of b) total += solidLength(token);
  if (total === 0 || (2 * shared) / total < MIN_SIMILARITY) return null;
  slideTogether(a, diff.a);
  slideTogether(b, diff.b);
  return { removed: toRanges(removed, a, diff.a), added: toRanges(added, b, diff.b) };
}

/**
 * Splits highlighting tokens at the edges of `ranges`, so each piece keeps its token's colour
 * and says whether it is changed. `tokens` spell out the line's text in order.
 */
export function markChanged(tokens: readonly Token[], ranges: readonly Range[]): MarkedToken[] {
  const pieces: MarkedToken[] = [];
  let offset = 0;
  let next = 0;
  for (const token of tokens) {
    const end = offset + token.text.length;
    let at = offset;
    while (at < end) {
      while (next < ranges.length && ranges[next][1] <= at) next++;
      const range = ranges[next];
      let to = end;
      let changed = false;
      if (range && range[0] < end) {
        if (range[0] > at) {
          to = range[0];
        } else {
          to = Math.min(range[1], end);
          changed = true;
        }
      }
      const text = token.text.slice(at - offset, to - offset);
      pieces.push({ text, className: token.className, changed });
      at = to;
    }
    offset = end;
  }
  return pieces;
}

/** Display hunks' lines already paired, and each paired line's partner. */
const paired = new WeakSet<readonly DiffLine[]>();
const partners = new WeakMap<DiffLine, DiffLine>();
/** Each line's changed parts, once worked out; empty when it has none or stays plain. */
const emphases = new WeakMap<DiffLine, readonly Range[]>();
const NONE: readonly Range[] = [];

/**
 * The changed parts of a removed or added line of a display hunk (`lines`, the hunk's lines as
 * shown), or null when the line has none to mark.
 */
export function emphasisOf(
  line: DiffLine,
  lines: readonly DiffLine[] | undefined,
): readonly Range[] | null {
  if (line.kind === "context" || !lines) return null;
  let ranges = emphases.get(line);
  if (ranges === undefined) {
    if (!paired.has(lines)) {
      paired.add(lines);
      for (const [removed, added] of pairLines(lines)) {
        partners.set(lines[removed], lines[added]);
        partners.set(lines[added], lines[removed]);
      }
    }
    const partner = partners.get(line);
    if (!partner) {
      emphases.set(line, NONE);
      return null;
    }
    const [removed, added] = line.kind === "removed" ? [line, partner] : [partner, line];
    const result = changedRanges(removed.text, added.text);
    emphases.set(removed, result?.removed ?? NONE);
    emphases.set(added, result?.added ?? NONE);
    ranges = (line === removed ? result?.removed : result?.added) ?? NONE;
  }
  return ranges.length > 0 ? ranges : null;
}
