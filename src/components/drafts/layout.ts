/**
 * Where drafts and the comment box go in the diff stream.
 *
 * The stream model (`diff/model.ts`) is built first, without comments; `withDrafts` then inserts
 * a `draft` row after the row each comment belongs to and shifts the model's row indexes, so
 * the rest of the viewer never has to know about comments:
 *
 * - a line or range draft goes right below its last line, on its side: an old (LEFT) line is a
 *   removed or context row, a new (RIGHT) line an added or context row;
 * - a file-level draft goes right below the file header, and so does a draft written on another
 *   revision (one waiting for triage after a move, ticket 16), badged "Needs triage";
 * - a draft turned into a general PR comment in triage isn't shown (the drafts panel lists it);
 * - a LEFT draft whose removed line is hidden because its block is applied (shown as resulting
 *   code) leaves a marker right below its hunk's header instead, so it is never hidden without
 *   a trace; holding ⌥ (peek) brings the line and the draft back;
 * - a draft whose line isn't shown otherwise (collapsed context after a restart, a hunk the
 *   "Hide whitespace" diff left out) goes below the closest line above it that is shown, and its
 *   card names its line;
 * - the comment box goes where a draft on its target would, after any drafts already there;
 * - existing review threads (ticket 14, inserted before) come first: drafts and the box go
 *   after the threads of their line.
 *
 * Collapsed files (by hand, or fully applied) show no comments, like the rest of their content;
 * their header counts the drafts instead, and opening a box on one expands it first.
 */
import type { DiffFile, Draft, DraftTarget } from "../../lib/core";
import type { Row, StreamModel } from "../diff/model";
import { LinePlacer, type Side } from "../diff/placement";

/** The comment box being written: where it goes and what it knows about its target. */
export interface ComposerState {
  /** The item of the stream it was opened on (a file, or a section of one). */
  file: number;
  path: string;
  target: DraftTarget;
  /** The target is outside the diff: the draft will post as a file comment. */
  outsideDiff: boolean;
  /** The target's new lines, for the suggestion button; null when a suggestion can't be made. */
  suggestionLines: string[] | null;
  /** Bumped on every open, so the box takes focus again. */
  serial: number;
}

/** What a `draft` row shows. */
export type CommentItem =
  /** A saved draft; `stale` when it was written on another revision than the one shown. */
  | { kind: "draft"; draft: Draft; stale: boolean }
  | { kind: "composer"; composer: ComposerState }
  /** Drafts on removed lines that an applied block hides, marked on their hunk. */
  | { kind: "hidden"; hunk: number; drafts: Draft[] };

export type DraftRow = Extract<Row, { type: "draft" }>;

export interface DraftLayout {
  /** The drafts to show inline (none when "Show drafts" is off). */
  drafts: readonly Draft[];
  composer: ComposerState | null;
  /** The head commit of the revision shown. */
  head: string;
  /** Whether a file is collapsed (its comments aren't shown either). */
  collapsed: (file: number) => boolean;
}

/** Inserts comment rows into `model` (see the module docs). The model's files are the stream's
 * items: a file split across sections takes each draft in the section showing its line (see
 * `../diff/placement.ts`); the box goes in the item it was opened on. Returns `model` itself when
 * there is nothing to insert. */
export function withDrafts(model: StreamModel, files: DiffFile[], layout: DraftLayout): StreamModel {
  const { rows, fileRows, stops } = model;
  if (layout.drafts.length === 0 && !layout.composer) return model;
  const placer = new LinePlacer(model, files, layout.collapsed);

  /** Items to insert after an (original) row index. Existing review threads (ticket 14) stay
   * right below the row they belong to: drafts and the box go after them. */
  const after = new Map<number, CommentItem[]>();
  const insertAfter = (at: number, item: CommentItem) => {
    let row = at;
    while (rows[row + 1]?.type === "thread") row++;
    const list = after.get(row);
    if (list) list.push(item);
    else after.set(row, [item]);
  };
  /** Per hunk header row: the drafts its applied blocks hide. */
  const hidden = new Map<number, { hunk: number; drafts: Draft[] }>();

  // What goes below a header first (file-level drafts, drafts from another revision, a box on
  // the file), then what goes on lines, in the core's order: drafts, then the box.
  const lines: { path: string; side: Side; line: number; item: CommentItem; only?: number }[] = [];
  for (const draft of layout.drafts) {
    const stale = draft.headOid !== layout.head;
    const item: CommentItem = { kind: "draft", draft, stale };
    if (stale || draft.side === null || draft.endLine === null) {
      const top = placer.top(draft.path);
      if (top) insertAfter(top.row, item);
    } else {
      lines.push({ path: draft.path, side: draft.side, line: draft.endLine, item });
    }
  }
  const { composer } = layout;
  if (composer && placer.shows(composer.file)) {
    const item: CommentItem = { kind: "composer", composer };
    if (composer.target.kind === "file") {
      insertAfter(fileRows[composer.file], item);
    } else {
      lines.push({
        path: composer.path,
        side: composer.target.side,
        line: composer.target.end,
        item,
        only: composer.file,
      });
    }
  }
  for (const { path, side, line, item, only } of lines) {
    const placed = placer.line(path, side, line, item.kind === "draft", only);
    if (!placed) continue;
    if (placed.kind === "row") {
      insertAfter(placed.row, item);
    } else if (item.kind === "draft") {
      const entry = hidden.get(placed.row);
      if (entry) entry.drafts.push(item.draft);
      else hidden.set(placed.row, { hunk: placed.hunk, drafts: [item.draft] });
    }
  }
  for (const [row, { hunk, drafts }] of hidden) insertAfter(row, { kind: "hidden", hunk, drafts });
  if (after.size === 0) return model;

  const out: Row[] = [];
  const moved = new Array<number>(rows.length);
  rows.forEach((row, index) => {
    moved[index] = out.length;
    out.push(row);
    for (const item of after.get(index) ?? []) {
      out.push({ type: "draft", key: keyOf(row.file, item), file: row.file, item });
    }
  });
  return {
    rows: out,
    fileRows: fileRows.map((index) => moved[index]),
    stops: stops.map((stop) => ({ ...stop, row: moved[stop.row] })),
  };
}

function keyOf(file: number, item: CommentItem): string {
  switch (item.kind) {
    case "draft":
      return `${file}d${item.draft.id}`;
    case "composer":
      return `${file}dc`;
    case "hidden":
      return `${file}dh${item.hunk}`;
  }
}

/** Whether every line of `start..=end` on `side` is inside one display hunk of `file`: the
 * core's rule for a line thread (otherwise the draft posts as a file comment). */
export function inOneHunk(
  file: DiffFile,
  side: "LEFT" | "RIGHT",
  start: number,
  end: number,
): boolean {
  return file.hunks.some((hunk) => {
    const [first, count] =
      side === "LEFT" ? [hunk.oldStart, hunk.oldLines] : [hunk.newStart, hunk.newLines];
    return count > 0 && start >= first && end < first + count;
  });
}

/** The new-side text of lines `start..=end`, from the file's hunks; null if any is missing. */
export function newLines(file: DiffFile, start: number, end: number): string[] | null {
  const byLine = new Map<number, string>();
  for (const hunk of file.hunks) {
    for (const line of hunk.lines) {
      if (line.kind !== "removed" && line.newLine !== null && line.newLine >= start) {
        if (line.newLine <= end) byLine.set(line.newLine, line.text);
      }
    }
  }
  const out: string[] = [];
  for (let n = start; n <= end; n++) {
    const text = byLine.get(n);
    if (text === undefined) return null;
    out.push(text);
  }
  return out;
}
