/**
 * The diff stream as a flat list of rows, built from the core's view model and the viewer's
 * per-file state (expanded gaps, full-file toggles, collapsed files, loaded context).
 *
 * One file renders as: header, then for each display hunk the gap before it and the hunk
 * (header + lines), then the gap after the last hunk, then an end cap. Files without hunks
 * (binary, pure renames, collapsed noise…) render as a single notice. The full-file view is the
 * same layout with every gap expanded, so hunk headers (and, later, their apply toggles) stay.
 */
import type { DiffFile, DiffHunk, DiffLine } from "../../lib/core";
import type { LineRef, Segment } from "./highlight";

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
  | { type: "hunk"; key: string; file: number; hunk: number }
  | {
      type: "line";
      key: string;
      file: number;
      /** The display hunk the line belongs to; null for expanded context. */
      hunk: number | null;
      line: DiffLine;
      highlight: LineRef;
    }
  | { type: "expander"; key: string; file: number; gap: number; hidden: number; edge: GapEdge }
  | { type: "loading"; key: string; file: number; lines: number }
  | { type: "end"; key: string; file: number };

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

/** Hunk lines grouped per side for highlighting: context and added lines read as the new file,
 * removed lines as the old one. Computed once per hunk. */
const hunkLayouts = new WeakMap<DiffHunk, HunkLayout>();

function hunkLayout(file: number, hunkIndex: number, hunk: DiffHunk): HunkLayout {
  let layout = hunkLayouts.get(hunk);
  if (!layout) {
    const newSide: Segment = { key: `${file}h${hunkIndex}+`, texts: [] };
    const oldSide: Segment = { key: `${file}h${hunkIndex}-`, texts: [] };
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

export function buildModel(
  files: DiffFile[],
  states: Record<number, FileState>,
  fullByDefault: boolean,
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
        key: `${fileIndex}h${hunkIndex}`,
        file: fileIndex,
        hunk: hunkIndex,
      });
      const { refs } = hunkLayout(fileIndex, hunkIndex, hunk);
      hunk.lines.forEach((line, lineIndex) =>
        rows.push({
          type: "line",
          key: `${fileIndex}h${hunkIndex}l${lineIndex}`,
          file: fileIndex,
          hunk: hunkIndex,
          line,
          highlight: refs[lineIndex],
        }),
      );
    });
    pushGap(file.hunks.length);
    rows.push({ type: "end", key: `${fileIndex}z`, file: fileIndex });
  });

  return { rows, fileRows, stops };
}
