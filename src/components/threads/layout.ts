/**
 * Where existing review threads (ticket 14) go in the diff stream.
 *
 * The stream model is built first (`diff/model.ts`, reopened blocks already swapped in by
 * `diff/since.ts`); `withThreads` inserts a `thread` row after the row each thread belongs to and
 * shifts the model's row indexes, before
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
import { LinePlacer, itemsByPath } from "../diff/placement";

/** What a `thread` row shows. */
export type ThreadItem =
  | { kind: "thread"; thread: Thread }
  /** Threads on removed lines that an applied block hides, marked on their hunk. */
  | { kind: "hidden"; hunk: number; threads: Thread[]; revealed: boolean };

export type ThreadRow = Extract<Row, { type: "thread" }>;

export interface ThreadLayout {
  /** The threads placed on the revision shown. */
  threads: readonly Thread[];
  /** Whether a file is collapsed (its threads aren't shown either). */
  collapsed: (file: number) => boolean;
  /** Whether the hidden-threads marker of a hunk was opened. */
  revealed: (file: number, hunk: number) => boolean;
}

/** Inserts thread rows into `model` (see the module docs). The model's files are the stream's
 * items: a file split across sections takes each thread in the section showing its line (see
 * `../diff/placement.ts`). Returns `model` itself when there is nothing to insert. */
export function withThreads(
  model: StreamModel,
  files: DiffFile[],
  layout: ThreadLayout,
): StreamModel {
  const { rows, fileRows, stops } = model;
  if (layout.threads.length === 0) return model;
  const placer = new LinePlacer(model, files, layout.collapsed);

  /** Items to insert after an (original) row index. */
  const after = new Map<number, ThreadItem[]>();
  const insertAfter = (row: number, item: ThreadItem) => {
    const list = after.get(row);
    if (list) list.push(item);
    else after.set(row, [item]);
  };
  /** Per hunk header row: the threads its applied blocks hide. */
  const hidden = new Map<number, { file: number; hunk: number; threads: Thread[] }>();

  // File-level threads first, then line threads: on one row, file-level ones (under the header)
  // come before anything else.
  const lineThreads: Thread[] = [];
  for (const thread of layout.threads) {
    const { position } = thread;
    if (position.kind !== "placed") continue;
    if (position.side === null || position.endLine === null) {
      const top = placer.top(position.path);
      if (top) insertAfter(top.row, { kind: "thread", thread });
    } else {
      lineThreads.push(thread);
    }
  }
  for (const thread of lineThreads) {
    const { position } = thread;
    if (position.kind !== "placed" || position.side === null || position.endLine === null) continue;
    const placed = placer.line(position.path, position.side, position.endLine, true);
    if (!placed) continue;
    if (placed.kind === "row") {
      insertAfter(placed.row, { kind: "thread", thread });
    } else {
      const entry = hidden.get(placed.row);
      if (entry) entry.threads.push(thread);
      else hidden.set(placed.row, { file: placed.file, hunk: placed.hunk, threads: [thread] });
    }
  }
  for (const [row, { file, hunk, threads }] of hidden) {
    const revealed = layout.revealed(file, hunk);
    insertAfter(row, { kind: "hidden", hunk, threads, revealed });
    if (revealed) for (const thread of threads) insertAfter(row, { kind: "thread", thread });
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

/** Per item of the stream: how many threads its file has placed, and how many of those are
 * open. */
export function countThreads(
  files: DiffFile[],
  threads: readonly Thread[],
): { total: number; open: number }[] {
  const counts = files.map(() => ({ total: 0, open: 0 }));
  const byPath = itemsByPath(files);
  for (const thread of threads) {
    if (thread.position.kind !== "placed") continue;
    for (const file of byPath.get(thread.position.path) ?? []) {
      counts[file].total++;
      if (!thread.isResolved) counts[file].open++;
    }
  }
  return counts;
}
