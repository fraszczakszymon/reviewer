/**
 * Where existing review threads (ticket 14) go in the diff stream.
 *
 * The stream model is built first (`diff/model.ts`, then reopened blocks); `withThreads` inserts a
 * `thread` row after the row each thread belongs to and shifts the model's row indexes, before
 * drafts go in (`drafts/layout.ts` puts drafts and the comment box after the threads of a line):
 *
 * - a line or range thread goes right below its last line, on its side (an old, LEFT, line is a
 *   removed or context row; a new, RIGHT, line an added or context row);
 * - a file-level thread goes right below the file header;
 * - a LEFT thread whose removed line is hidden because its block is applied (shown as resulting
 *   code) leaves a marker right below its hunk's header instead, so hiding the lines never hides
 *   a conversation; the marker reveals the threads below it, and holding ⌥ (peek) brings the
 *   lines and their threads back;
 * - a thread whose line isn't shown otherwise (collapsed context, a hunk "Hide whitespace" left
 *   out) goes below the closest line above it that is shown; its card names its line.
 *
 * Collapsed files show no threads, like the rest of their content; their header counts them.
 */
import type { DiffFile, Thread } from "../../lib/core";
import type { Row, StreamModel } from "../diff/model";

/** What a `thread` row shows. */
export type ThreadItem =
  | { kind: "thread"; thread: Thread }
  /** Threads on removed lines that an applied block hides, marked on their hunk. */
  | { kind: "hidden"; hunk: number; threads: Thread[]; revealed: boolean };

export type ThreadRow = Extract<Row, { type: "thread" }>;
type LineRow = Extract<Row, { type: "line" }>;

export interface ThreadLayout {
  /** The threads placed on the revision shown. */
  threads: readonly Thread[];
  /** Whether a file is collapsed (its threads aren't shown either). */
  collapsed: (file: number) => boolean;
  /** Whether the hidden-threads marker of a hunk was opened. */
  revealed: (file: number, hunk: number) => boolean;
}

interface Placed {
  side: "LEFT" | "RIGHT";
  line: number;
  thread: Thread;
}

/** Inserts thread rows into `model` (see the module docs). Returns `model` itself when there is
 * nothing to insert. */
export function withThreads(
  model: StreamModel,
  files: DiffFile[],
  layout: ThreadLayout,
): StreamModel {
  const { rows, fileRows, stops } = model;
  if (layout.threads.length === 0) return model;

  const fileByPath = new Map(files.map((file, index) => [file.path, index]));
  const perFile = new Map<number, { top: Thread[]; lines: Placed[] }>();
  for (const thread of layout.threads) {
    const { position } = thread;
    if (position.kind !== "placed") continue;
    const file = fileByPath.get(position.path);
    if (file === undefined) continue;
    let entry = perFile.get(file);
    if (!entry) perFile.set(file, (entry = { top: [], lines: [] }));
    if (position.side === null || position.endLine === null) entry.top.push(thread);
    else entry.lines.push({ side: position.side, line: position.endLine, thread });
  }
  if (perFile.size === 0) return model;

  /** Items to insert after an (original) row index. */
  const after = new Map<number, ThreadItem[]>();
  const insertAfter = (row: number, item: ThreadItem) => {
    const list = after.get(row);
    if (list) list.push(item);
    else after.set(row, [item]);
  };

  for (const [fileIndex, { top, lines }] of perFile) {
    const header = fileRows[fileIndex];
    if (header === undefined || layout.collapsed(fileIndex)) continue;
    const end = (fileRows[fileIndex + 1] ?? rows.length) - 1;
    for (const thread of top) insertAfter(header, { kind: "thread", thread });
    if (lines.length === 0) continue;

    const at = new Map<string, number>();
    const lineRows: number[] = [];
    const hunkRows = new Map<number, number>();
    for (let index = header + 1; index <= end; index++) {
      const row = rows[index];
      if (row.type === "line") {
        lineRows.push(index);
        if (row.line.kind !== "added" && row.line.oldLine !== null) {
          at.set(`L${row.line.oldLine}`, index);
        }
        if (row.line.kind !== "removed" && row.line.newLine !== null) {
          at.set(`R${row.line.newLine}`, index);
        }
      } else if (row.type === "hunk") {
        hunkRows.set(row.hunk, index);
      }
    }

    const hidden = new Map<number, Thread[]>();
    for (const placed of lines) {
      const exact = at.get(`${placed.side === "LEFT" ? "L" : "R"}${placed.line}`);
      if (exact !== undefined) {
        insertAfter(exact, { kind: "thread", thread: placed.thread });
        continue;
      }
      const hunk =
        placed.side === "LEFT" ? removedLineHunk(files[fileIndex], placed.line) : null;
      if (hunk !== null && hunkRows.has(hunk)) {
        const list = hidden.get(hunk);
        if (list) list.push(placed.thread);
        else hidden.set(hunk, [placed.thread]);
        continue;
      }
      insertAfter(closestAbove(rows, lineRows, placed) ?? header, {
        kind: "thread",
        thread: placed.thread,
      });
    }
    for (const [hunk, threads] of hidden) {
      const row = hunkRows.get(hunk)!;
      const revealed = layout.revealed(fileIndex, hunk);
      insertAfter(row, { kind: "hidden", hunk, threads, revealed });
      if (revealed) for (const thread of threads) insertAfter(row, { kind: "thread", thread });
    }
  }
  if (after.size === 0) return model;

  const out: Row[] = [];
  const moved = new Array<number>(rows.length);
  rows.forEach((row, index) => {
    moved[index] = out.length;
    out.push(row);
    for (const item of after.get(index) ?? []) {
      out.push({ type: "thread", key: keyOf(row.file, item), file: row.file, item });
    }
  });
  return {
    rows: out,
    fileRows: fileRows.map((index) => moved[index]),
    stops: stops.map((stop) => ({ ...stop, row: moved[stop.row] })),
  };
}

function keyOf(file: number, item: ThreadItem): string {
  return item.kind === "thread" ? `${file}t${item.thread.id}` : `${file}th${item.hunk}`;
}

/** The display hunk showing old line `line` as a removed line, if any. */
function removedLineHunk(file: DiffFile | undefined, line: number): number | null {
  if (!file) return null;
  const index = file.hunks.findIndex((hunk) =>
    hunk.lines.some((l) => l.kind === "removed" && l.oldLine === line),
  );
  return index < 0 ? null : index;
}

/** The last shown line row at or above the target line on its side. */
function closestAbove(rows: Row[], lineRows: number[], placed: Placed): number | null {
  let found: number | null = null;
  for (const index of lineRows) {
    const { line } = rows[index] as LineRow;
    const number =
      placed.side === "LEFT"
        ? line.kind === "added"
          ? null
          : line.oldLine
        : line.kind === "removed"
          ? null
          : line.newLine;
    if (number !== null && number <= placed.line) found = index;
  }
  return found;
}

/** Per file of the view: how many threads are placed in it, and how many of those are open. */
export function countThreads(
  files: DiffFile[],
  threads: readonly Thread[],
): { total: number; open: number }[] {
  const counts = files.map(() => ({ total: 0, open: 0 }));
  const index = new Map(files.map((file, i) => [file.path, i]));
  for (const thread of threads) {
    if (thread.position.kind !== "placed") continue;
    const file = index.get(thread.position.path);
    if (file === undefined) continue;
    counts[file].total++;
    if (!thread.isResolved) counts[file].open++;
  }
  return counts;
}
