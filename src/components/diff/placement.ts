/**
 * Where line-anchored things (review threads, drafts, the comment box) go in a stream model.
 *
 * The stream's "files" are its items: in the tree view each changed file, in the top-to-bottom
 * view each section (a file within one layer), so one path can show in several items, each with
 * some of its hunks. A thing anchored to a line goes into the item that shows that line:
 *
 * 1. right below the row showing the line, on its side (an old, LEFT, line is a removed or
 *    context row; a new, RIGHT, line an added or context row);
 * 2. else, for a removed line hidden because its block is applied (shown as resulting code), on
 *    the header of the hunk that holds it (the caller leaves a marker there);
 * 3. else below the closest shown line above it, in the item where that line is closest;
 * 4. else below the header of the first item showing the path.
 *
 * Collapsed items show nothing, like the rest of their content: they're never chosen.
 */
import type { DiffFile } from "../../lib/core";
import type { Row, StreamModel } from "./model";

type LineRow = Extract<Row, { type: "line" }>;

export type Side = "LEFT" | "RIGHT";

export type Placement =
  /** Below row `row` of item `file`. */
  | { kind: "row"; file: number; row: number }
  /** On the header (row `row`) of display hunk `hunk` of item `file`, whose applied block hides
   * the removed line. */
  | { kind: "hidden"; file: number; hunk: number; row: number };

interface ItemLines {
  header: number;
  /** `L<old line>` / `R<new line>` → row. */
  at: Map<string, number>;
  lineRows: number[];
  hunkRows: Map<number, number>;
}

export class LinePlacer {
  private readonly byPath = new Map<string, number[]>();
  private readonly cache = new Map<number, ItemLines>();

  constructor(
    private readonly model: StreamModel,
    private readonly files: DiffFile[],
    collapsed: (file: number) => boolean,
  ) {
    files.forEach((file, index) => {
      if (collapsed(index) || model.fileRows[index] === undefined) return;
      const list = this.byPath.get(file.path);
      if (list) list.push(index);
      else this.byPath.set(file.path, [index]);
    });
  }

  /** Whether item `file` is shown expanded (it can take things). */
  shows(file: number): boolean {
    const path = this.files[file]?.path;
    return path !== undefined && (this.byPath.get(path)?.includes(file) ?? false);
  }

  /** Below the header of the first expanded item showing `path` (file-level things). */
  top(path: string): Placement | null {
    const file = this.byPath.get(path)?.[0];
    return file === undefined ? null : { kind: "row", file, row: this.model.fileRows[file] };
  }

  /**
   * Where a thing on `line` of `side` goes. `hideable`: it may sit on a hunk header when an
   * applied block hides its removed line. `only` restricts it to one item (the comment box,
   * opened on lines of that item).
   */
  line(path: string, side: Side, line: number, hideable: boolean, only?: number): Placement | null {
    const all = this.byPath.get(path) ?? [];
    const candidates = only === undefined ? all : all.filter((file) => file === only);
    if (candidates.length === 0) return null;
    const key = `${side === "LEFT" ? "L" : "R"}${line}`;
    for (const file of candidates) {
      const row = this.lines(file).at.get(key);
      if (row !== undefined) return { kind: "row", file, row };
    }
    if (hideable && side === "LEFT") {
      for (const file of candidates) {
        const hunk = removedLineHunk(this.files[file], line);
        const row = hunk === null ? undefined : this.lines(file).hunkRows.get(hunk);
        if (hunk !== null && row !== undefined) return { kind: "hidden", file, hunk, row };
      }
    }
    let best: { file: number; row: number; number: number } | null = null;
    for (const file of candidates) {
      const found = closestAbove(this.model.rows, this.lines(file).lineRows, side, line);
      if (found && (!best || found.number > best.number)) best = { file, ...found };
    }
    if (best) return { kind: "row", file: best.file, row: best.row };
    const file = candidates[0];
    return { kind: "row", file, row: this.lines(file).header };
  }

  private lines(file: number): ItemLines {
    let entry = this.cache.get(file);
    if (entry) return entry;
    const { rows, fileRows } = this.model;
    const header = fileRows[file];
    const end = (fileRows[file + 1] ?? rows.length) - 1;
    entry = { header, at: new Map(), lineRows: [], hunkRows: new Map() };
    for (let index = header + 1; index <= end; index++) {
      const row = rows[index];
      if (row.type === "line") {
        entry.lineRows.push(index);
        if (row.line.kind !== "added" && row.line.oldLine !== null) {
          entry.at.set(`L${row.line.oldLine}`, index);
        }
        if (row.line.kind !== "removed" && row.line.newLine !== null) {
          entry.at.set(`R${row.line.newLine}`, index);
        }
      } else if (row.type === "hunk") {
        entry.hunkRows.set(row.hunk, index);
      }
    }
    this.cache.set(file, entry);
    return entry;
  }
}

/** The display hunk showing old line `line` as a removed line, if any. */
function removedLineHunk(file: DiffFile | undefined, line: number): number | null {
  if (!file) return null;
  const index = file.hunks.findIndex((hunk) =>
    hunk.lines.some((l) => l.kind === "removed" && l.oldLine === line),
  );
  return index < 0 ? null : index;
}

/** The last shown line row at or above the target line on its side, and its line number. */
function closestAbove(
  rows: Row[],
  lineRows: number[],
  side: Side,
  target: number,
): { row: number; number: number } | null {
  let found: { row: number; number: number } | null = null;
  for (const index of lineRows) {
    const { line } = rows[index] as LineRow;
    const number =
      side === "LEFT"
        ? line.kind === "added"
          ? null
          : line.oldLine
        : line.kind === "removed"
          ? null
          : line.newLine;
    if (number !== null && number <= target) found = { row: index, number };
  }
  return found;
}

/** Per path, the items showing it, in stream order (a file split across sections shows in
 * several; counts on headers count the file's threads and drafts in each). */
export function itemsByPath(files: DiffFile[]): Map<string, number[]> {
  const byPath = new Map<string, number[]>();
  files.forEach((file, index) => {
    const list = byPath.get(file.path);
    if (list) list.push(index);
    else byPath.set(file.path, [index]);
  });
  return byPath;
}
