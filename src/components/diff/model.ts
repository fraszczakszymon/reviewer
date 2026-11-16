/**
 * The diff stream as a flat list of rows, built from the core's view model and the viewer's
 * per-file state (expanded gaps, full-file toggles, collapsed files, loaded context).
 *
 * One file renders as: header, then for each display hunk the gap before it and the hunk
 * (header + lines), then the gap after the last hunk, then an end cap. Files without hunks
 * (binary, pure renames, collapsed noise…) render as a single notice. The full-file view is the
 * same layout with every gap expanded, so hunk headers (and their apply toggles) stay.
 *
 * Applied change blocks render as the resulting code: their removed lines are left out and their
 * added lines read as plain code, unless ⌥ is held (peek). Line rows keep their keys either way,
 * so the virtualized stream keeps measured heights and the row at the top stays put.
 */
import type { DiffFile, DiffHunk, DiffLine, DiffOfDiffsLine } from "../../lib/core";
import type { CommentItem } from "../drafts/layout";
import type { ThreadItem } from "../threads/layout";
import type { LineRef, Segment } from "./highlight";
import type { AppliedFlags } from "./review";

/** Lines revealed by one click on an expander. */
export const EXPAND_STEP = 20;

/** Lines revealed in one gap: from its top (below the previous hunk) and its bottom (above the
 * next one). */
export interface GapReveal {
  top: number;
  bottom: number;
}

/** What the viewer remembers about one file while the diff is open. */
export interface FileState {
  /** Revealed lines per gap index. */
  reveal?: Record<number, GapReveal>;
  /** The file's own full-file toggle; unset follows the global default. */
  fullFile?: boolean;
  collapsed?: boolean;
  /** Unchanged lines read so far, by new-side line number. */
  context?: Map<number, DiffLine>;
  /** Every gap's lines are in `context`. */
  fullLoaded?: boolean;
  /** A noise file's diff, loaded on request. */
  loaded?: DiffFile;
  /** Show a noise file's diff instead of collapsing it. */
  showNoise?: boolean;
  /** Reads in flight. */
  busy?: boolean;
  error?: string;
}

export type NoticeKind = "binary" | "pureRename" | "noise" | "metadata";

export type GapEdge = "start" | "middle" | "end";

export type Row =
  | { type: "file"; key: string; file: number }
  | { type: "notice"; key: string; file: number; notice: NoticeKind }
  | { type: "error"; key: string; file: number; message: string }
  /** `compact`: in a file shown in full, where the `@@` line would cut the code: no height, only
   * the hunk's eye over the right end of its first line. */
  | { type: "hunk"; key: string; file: number; hunk: number; compact?: boolean }
  /** A reopened block's label (ticket 11; added by `withReopened` in `reopened.tsx`). */
  | { type: "reopened"; key: string; file: number; hunk: number | null; block: number }
  /** A line of a reopened block's diff of diffs; `line` null folds `skipped` unchanged lines. */
  | {
      type: "diffOfDiffs";
      key: string;
      file: number;
      hunk: number | null;
      block: number;
      line: DiffOfDiffsLine | null;
      skipped: number;
      /** The keys of the block's line rows it stands for in the normal diff (the same line, or
       * for a line gone since applying, the next one; every line of a folded run), so the scroll
       * position holds when ⌥ swaps one for the other. */
      aliases?: string[];
    }
  | {
      type: "line";
      key: string;
      file: number;
      /** The display hunk the line belongs to; null for expanded context. */
      hunk: number | null;
      line: DiffLine;
      highlight: LineRef;
      /** An added line of an applied block, shown as resulting code. */
      applied?: boolean;
      /** An added line of a change that isn't this item's (a Guided card shows only its own
       * changes as a diff; the rest of a shared hunk reads as resulting code, dimmed). */
      foreign?: boolean;
      /** Removed lines of an applied block (a deletion, nothing added in their place) are hidden
       * just above (or below) this line. */
      removedAbove?: boolean;
      removedBelow?: boolean;
    }
  | { type: "expander"; key: string; file: number; gap: number; hidden: number; edge: GapEdge }
  /** Unchanged lines being read: `lines` of them from new-side line `from`. */
  | { type: "loading"; key: string; file: number; lines: number; from: number }
  | { type: "end"; key: string; file: number }
  /** A draft, the comment box, or a marker for drafts on hidden lines (ticket 12). `buildModel`
   * never makes these: `../drafts/layout.ts` inserts them after the row they belong to. */
  | { type: "draft"; key: string; file: number; item: CommentItem }
  /** An existing review thread, or a marker for threads on hidden lines (ticket 14). `buildModel`
   * never makes these: `../threads/layout.ts` inserts them after the row they belong to. */
  | { type: "thread"; key: string; file: number; item: ThreadItem };

/** A `j`/`k` stop: a display hunk, or a file shown as a single item. */
export interface Stop {
  file: number;
  hunk: number | null;
  row: number;
}

export interface StreamModel {
  rows: Row[];
  /** Row index of each file's header. */
  fileRows: number[];
  stops: Stop[];
}

/** The file as shown: a noise file's loaded diff replaces its collapsed summary. */
export function shownFile(file: DiffFile, state: FileState | undefined): DiffFile {
  return state?.loaded ?? file;
}

/**
 * The index of `hunk` (from another layout of the same file: a Guided card and its whole file) in
 * `file`, by where it starts; -1 when it isn't there. With `nearest`, the hunk starting closest
 * above it instead (else the first).
 */
export function findHunk(file: DiffFile, hunk: DiffHunk | undefined, nearest = false): number {
  if (!hunk) return nearest && file.hunks.length > 0 ? 0 : -1;
  const at = file.hunks.findIndex(
    (other) => other.oldStart === hunk.oldStart && other.newStart === hunk.newStart,
  );
  if (at >= 0 || !nearest || file.hunks.length === 0) return at;
  // The closest above it by line (a card's hunks may be out of file order), else the first.
  let best = -1;
  file.hunks.forEach((other, index) => {
    if (other.newStart <= hunk.newStart && (best < 0 || other.newStart > file.hunks[best].newStart)) {
      best = index;
    }
  });
  return Math.max(0, best);
}

/** Whether a file shows in full (changes inline) rather than as hunks with collapsed context. */
export function isFullFile(
  file: DiffFile,
  state: FileState | undefined,
  fullByDefault: boolean,
): boolean {
  return file.gaps.length > 0 && (state?.fullFile ?? fullByDefault);
}

/** Lines revealed in a gap, clamped to its size. */
export function revealed(state: FileState | undefined, gap: number, lines: number): GapReveal {
  const reveal = state?.reveal?.[gap];
  const top = Math.min(reveal?.top ?? 0, lines);
  const bottom = Math.min(reveal?.bottom ?? 0, lines - top);
  return { top, bottom };
}

interface HunkLayout {
  refs: LineRef[];
}

/**
 * A hunk's id in keys: where it starts. Not its index: the same file can be laid out with other
 * hunks (a Guided card's own, or its whole file in full), and keys must not name another hunk's
 * rows there (the highlighter caches by them; the stream keeps its place by them).
 */
function hunkId(hunk: DiffHunk): string {
  return `${hunk.oldStart}.${hunk.newStart}`;
}

/** Hunk lines grouped per side for highlighting: context and added lines read as the new file,
 * removed lines as the old one. Computed once per hunk. */
const hunkLayouts = new WeakMap<DiffHunk, HunkLayout>();

function hunkLayout(file: number, hunk: DiffHunk): HunkLayout {
  let layout = hunkLayouts.get(hunk);
  if (!layout) {
    const newSide: Segment = { key: `${file}h${hunkId(hunk)}+`, texts: [] };
    const oldSide: Segment = { key: `${file}h${hunkId(hunk)}-`, texts: [] };
    const refs = hunk.lines.map((line) => {
      const segment = line.kind === "removed" ? oldSide : newSide;
      segment.texts.push(line.text);
      return { segment, index: segment.texts.length - 1 };
    });
    layout = { refs };
    hunkLayouts.set(hunk, layout);
  }
  return layout;
}

/** How applied blocks render. */
export interface AppliedRender {
  flags: AppliedFlags;
  /** ⌥ is held: show applied blocks as diffs, without changing state. */
  peek: boolean;
}

/**
 * `own`: per file, the blocks it shows as changes (null for all). Lines of other blocks (another
 * Guided card's part of a shared hunk) render as resulting code, unless ⌥ peeks.
 */
export function buildModel(
  files: DiffFile[],
  states: Record<number, FileState>,
  fullByDefault: boolean,
  applied: AppliedRender | null = null,
  own: readonly (ReadonlySet<number> | null)[] | null = null,
): StreamModel {
  const rows: Row[] = [];
  const fileRows: number[] = [];
  const stops: Stop[] = [];

  files.forEach((original, fileIndex) => {
    const state = states[fileIndex];
    const file = shownFile(original, state);
    fileRows.push(rows.length);
    rows.push({ type: "file", key: `${fileIndex}`, file: fileIndex });
    if (state?.error) {
      rows.push({ type: "error", key: `${fileIndex}e`, file: fileIndex, message: state.error });
    }

    const single = (notice: NoticeKind | null) => {
      stops.push({ file: fileIndex, hunk: null, row: fileRows[fileIndex] });
      if (notice) rows.push({ type: "notice", key: `${fileIndex}n`, file: fileIndex, notice });
      rows.push({ type: "end", key: `${fileIndex}z`, file: fileIndex });
    };
    if (state?.collapsed) return single(null);
    if (original.noise && !(state?.showNoise && state.loaded)) return single("noise");
    if (file.hunks.length === 0) {
      return single(file.binary ? "binary" : file.pureRename ? "pureRename" : "metadata");
    }

    const full = isFullFile(file, state, fullByDefault);
    const context = state?.context;

    const pushContext = (gap: number, from: number, count: number) => {
      if (count <= 0) return;
      const segment: Segment = { key: `${fileIndex}g${gap}:${from}:${count}`, texts: [] };
      const lines: DiffLine[] = [];
      for (let n = from; n < from + count; n++) {
        const line = context?.get(n);
        if (!line) {
          rows.push({
            type: "loading",
            key: `${fileIndex}l${from}`,
            file: fileIndex,
            lines: count,
            from,
          });
          return;
        }
        lines.push(line);
        segment.texts.push(line.text);
      }
      lines.forEach((line, index) =>
        rows.push({
          type: "line",
          key: `${fileIndex}c${line.newLine}`,
          file: fileIndex,
          hunk: null,
          line,
          highlight: { segment, index },
        }),
      );
    };

    const pushGap = (gapIndex: number) => {
      const gap = file.gaps[gapIndex];
      if (!gap || gap.lines === 0) return;
      if (full) {
        pushContext(gapIndex, gap.newStart, gap.lines);
        return;
      }
      const { top, bottom } = revealed(state, gapIndex, gap.lines);
      pushContext(gapIndex, gap.newStart, top);
      const hidden = gap.lines - top - bottom;
      if (hidden > 0) {
        rows.push({
          type: "expander",
          key: `${fileIndex}x${gapIndex}`,
          file: fileIndex,
          gap: gapIndex,
          hidden,
          edge: gapIndex === 0 ? "start" : gapIndex === file.hunks.length ? "end" : "middle",
        });
      }
      pushContext(gapIndex, gap.newStart + gap.lines - bottom, bottom);
    };

    file.hunks.forEach((hunk, hunkIndex) => {
      pushGap(hunkIndex);
      stops.push({ file: fileIndex, hunk: hunkIndex, row: rows.length });
      rows.push({
        type: "hunk",
        key: `${fileIndex}h${hunkId(hunk)}`,
        file: fileIndex,
        hunk: hunkIndex,
        ...(full ? { compact: true } : {}),
      });
      const { refs } = hunkLayout(fileIndex, hunk);
      const peek = !!applied?.peek;
      const flags = applied && !peek ? applied.flags[fileIndex] : undefined;
      const mine = peek ? null : (own?.[fileIndex] ?? null);
      let hidden = false;
      let last: Extract<Row, { type: "line" }> | null = null;
      for (let lineIndex = 0; lineIndex < hunk.lines.length; lineIndex++) {
        const line = hunk.lines[lineIndex];
        const foreign = !!mine && line.block !== null && !mine.has(line.block);
        const resulting = !foreign && !!flags && line.block !== null && !!flags[line.block];
        if (line.kind === "removed" && (resulting || foreign)) {
          // Only an applied change of its own marks where its removed lines were.
          if (resulting) hidden = true;
          continue;
        }
        const appliedLine = resulting && line.kind === "added";
        last = {
          type: "line",
          key: `${fileIndex}h${hunkId(hunk)}l${lineIndex}`,
          file: fileIndex,
          hunk: hunkIndex,
          line,
          highlight: refs[lineIndex],
          applied: appliedLine,
          foreign: foreign && line.kind === "added",
          // Replaced lines already show as tinted code; only a pure deletion needs a mark.
          removedAbove: hidden && !appliedLine,
        };
        rows.push(last);
        hidden = false;
      }
      // A deletion at the end of the hunk is marked on the line before it.
      if (hidden && last) last.removedBelow = true;
    });
    pushGap(file.hunks.length);
    rows.push({ type: "end", key: `${fileIndex}z`, file: fileIndex });
  });

  return { rows, fileRows, stops };
}
