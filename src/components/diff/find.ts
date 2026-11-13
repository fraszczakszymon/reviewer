/**
 * ⌘F in the Changes stream, the parts that are plain data (the hook and the bar are in
 * `FindBar.tsx`).
 *
 * **Matching** is a plain substring, case-insensitive by default; ignoring case folds ASCII
 * letters only, which is what `git grep -i` does in the core (it runs with `LC_ALL=C`), so the
 * lines the core finds and the matches marked here agree. Occurrences don't overlap and are
 * counted left to right.
 *
 * **Scope.**
 * - One hunk at a time: the slice shown (its hunk with the gaps around it, or its whole file when
 *   shown in full). Nothing is fetched: every line of it is a row (or loading, briefly).
 * - Every hunk in one scroll: the whole PR at the head revision. The stream has the lines of its
 *   hunks, and the core finds the rest (`git grep` on the head commit, for the files with hidden
 *   context). A file is **related** when a line of it holds the phrase: any line of its hunks
 *   (removed lines too, applied or not) or a line the core found. The stream then shows only
 *   related files (in the Guided view, each file's first card), expanded and in full, so every
 *   match is a row; lines still loading count from what the core found until they arrive.
 */
import type { DiffFile, FoundLine } from "../../lib/core";
import type { StreamRow } from "./DiffStream";
import type { Row, StreamModel } from "./model";

/** Files shown while finding across the PR, at most (the core reports at most as many). */
export const FIND_MAX_FILES = 100;
/** Matches listed (and counted) at most. */
export const FIND_MAX_MATCHES = 10_000;

/** `[start, end)` in a line's UTF-16 offsets. */
export type Range = readonly [start: number, end: number];

export interface FindQuery {
  phrase: string;
  caseSensitive: boolean;
}

export function sameQuery(a: FindQuery | null, b: FindQuery | null): boolean {
  return a === b || (!!a && !!b && a.phrase === b.phrase && a.caseSensitive === b.caseSensitive);
}

/** ASCII letters lowercased; every other character (and so every offset) stays. */
function foldAscii(text: string): string {
  return text.replace(/[A-Z]+/g, (run) => run.toLowerCase());
}

/** Where `query` occurs in `text`: non-overlapping, left to right. */
export function occurrences(text: string, query: FindQuery | null): Range[] {
  if (!query?.phrase || query.phrase.length > text.length) return [];
  const haystack = query.caseSensitive ? text : foldAscii(text);
  const needle = query.caseSensitive ? query.phrase : foldAscii(query.phrase);
  const found: Range[] = [];
  let at = haystack.indexOf(needle);
  while (at >= 0) {
    found.push([at, at + needle.length]);
    at = haystack.indexOf(needle, at + needle.length);
  }
  return found;
}

/**
 * Splits `pieces` (which spell out a line in order: highlighting tokens, maybe already split for
 * intraline emphasis) at the edges of `ranges`, each part saying which range holds it (-1 for
 * none).
 */
export function markRanges<T extends { text: string }>(
  pieces: readonly T[],
  ranges: readonly Range[],
): (T & { range: number })[] {
  const out: (T & { range: number })[] = [];
  let offset = 0;
  let next = 0;
  for (const piece of pieces) {
    const end = offset + piece.text.length;
    let at = offset;
    while (at < end) {
      while (next < ranges.length && ranges[next][1] <= at) next++;
      const range = ranges[next];
      let to = end;
      let inside = -1;
      if (range && range[0] < end) {
        if (range[0] > at) {
          to = range[0];
        } else {
          to = Math.min(range[1], end);
          inside = next;
        }
      }
      out.push({ ...piece, text: piece.text.slice(at - offset, to - offset), range: inside });
      at = to;
    }
    offset = end;
  }
  return out;
}

/** Whether a line of `file`'s hunks holds the phrase: added, context or removed. */
export function hunksHold(file: DiffFile, query: FindQuery): boolean {
  return file.hunks.some((hunk) =>
    hunk.lines.some((line) => occurrences(line.text, query).length > 0),
  );
}

/** Whether the stream can't show all of `file` without reading lines it doesn't have. */
export function hidesContext(file: DiffFile): boolean {
  return !file.noise && !!file.newPath && file.gaps.some((gap) => gap.lines > 0);
}

/**
 * Per item, its file in the view (`source`, null when items are the view's files): the items in
 * order with the first item of each file, the files in the order they first show.
 */
export function firstItems(
  itemCount: number,
  source: readonly number[] | null,
): { item: number; file: number }[] {
  const seen = new Set<number>();
  const firsts: { item: number; file: number }[] = [];
  for (let item = 0; item < itemCount; item++) {
    const file = source?.[item] ?? item;
    if (seen.has(file)) continue;
    seen.add(file);
    firsts.push({ item, file });
  }
  return firsts;
}

/**
 * The items shown while finding across the PR: per related file (its hunks hold the phrase, or
 * the core found it in `found`, keyed by new path), the file's first item, in stream order, at
 * most `max`.
 */
export function relatedItems(
  files: readonly DiffFile[],
  firsts: readonly { item: number; file: number }[],
  query: FindQuery,
  found: ReadonlyMap<string, readonly FoundLine[]>,
  max = FIND_MAX_FILES,
): { items: Set<number>; truncated: boolean } {
  const items = new Set<number>();
  for (const { item, file } of firsts) {
    const diffFile = files[file];
    if (!diffFile || diffFile.noise) continue;
    const related =
      (!!diffFile.newPath && (found.get(diffFile.newPath)?.length ?? 0) > 0) ||
      hunksHold(diffFile, query);
    if (!related) continue;
    if (items.size === max) return { items, truncated: true };
    items.add(item);
  }
  return { items, truncated: false };
}

/**
 * The stream model with only `keep`'s items: the others' rows go (their headers and stops too).
 * A left-out item keeps a header row index, the next kept row's (an empty span), so `fileRows`
 * stays ascending. `fromStream`: per row of `model`, its row in the result (a left-out row: the
 * next kept one).
 */
export function keepItems(
  model: StreamModel,
  keep: ReadonlySet<number>,
): { model: StreamModel; fromStream: number[] } {
  const rows: Row[] = [];
  const fromStream = new Array<number>(model.rows.length);
  model.rows.forEach((row, index) => {
    fromStream[index] = rows.length;
    if (keep.has(row.file)) rows.push(row);
  });
  const at = (row: number) => (row < fromStream.length ? fromStream[row] : rows.length);
  return {
    model: {
      rows,
      fileRows: model.fileRows.map(at),
      stops: model.stops
        .filter((stop) => keep.has(stop.file))
        .map((stop) => ({ ...stop, row: at(stop.row) })),
    },
    fromStream,
  };
}

/** `first` (rows to rows) then `second` (to rows of a layout with `length` rows). */
export function composeRows(
  first: readonly number[],
  second: readonly number[] | undefined,
  length: number,
): number[] {
  if (!second) return [...first];
  return first.map((row) => (row < second.length ? second[row] : length));
}

/** One match: an occurrence of the phrase in a row's line. */
export interface FindMatch {
  /** Its row in the stream as laid out. */
  row: number;
  /** That row's key. */
  key: string;
  /** Which occurrence of its line, from 0. */
  occurrence: number;
  /** On a line still loading (from what the core found): part of a loading row. */
  loading: boolean;
  /** Its line below the row's top, in lines (a line still loading); 0 otherwise. */
  lineOffset: number;
  /** The same match across rebuilds of the stream: its item, side and line number, occurrence. */
  id: string;
}

export interface FoundMatches {
  matches: FindMatch[];
  /** More than `FIND_MAX_MATCHES`: the rest aren't listed. */
  capped: boolean;
}

/**
 * Every match in `rows` (or only rows `indexes` of them, ascending), in stream order: lines, and
 * lines still loading from what the core found (`foundIn`: per item, its lines found, ascending).
 * Other rows (headers, a reopened block's diff of diffs, comments) aren't searched.
 */
export function collectMatches(
  rows: readonly StreamRow[],
  indexes: readonly number[] | null,
  query: FindQuery | null,
  foundIn: ((item: number) => readonly FoundLine[] | undefined) | null,
  limit = FIND_MAX_MATCHES,
): FoundMatches {
  const matches: FindMatch[] = [];
  if (!query?.phrase) return { matches, capped: false };
  const count = indexes ? indexes.length : rows.length;
  for (let position = 0; position < count; position++) {
    const index = indexes ? indexes[position] : position;
    const row = rows[index] as Row | undefined;
    if (!row) continue;
    if (row.type === "line") {
      const { line } = row;
      const side =
        line.kind === "removed" ? `-${line.oldLine ?? row.key}` : `+${line.newLine ?? row.key}`;
      const found = occurrences(line.text, query);
      for (let occurrence = 0; occurrence < found.length; occurrence++) {
        if (matches.length === limit) return { matches, capped: true };
        matches.push({
          row: index,
          key: row.key,
          occurrence,
          loading: false,
          lineOffset: 0,
          id: `${row.file}:${side}:${occurrence}`,
        });
      }
    } else if (row.type === "loading" && foundIn) {
      const lines = foundIn(row.file);
      if (!lines) continue;
      for (const found of lines) {
        if (found.line < row.from) continue;
        if (found.line >= row.from + row.lines) break;
        for (let occurrence = 0; occurrence < found.count; occurrence++) {
          if (matches.length === limit) return { matches, capped: true };
          matches.push({
            row: index,
            key: row.key,
            occurrence,
            loading: true,
            lineOffset: found.line - row.from,
            id: `${row.file}:+${found.line}:${occurrence}`,
          });
        }
      }
    }
  }
  return { matches, capped: false };
}

/** The first match at or after row `top` (-1 when there are none; the first when none are). */
export function firstFrom(matches: readonly FindMatch[], top: number): number {
  if (matches.length === 0) return -1;
  const at = matches.findIndex((match) => match.row >= top);
  return at >= 0 ? at : 0;
}
