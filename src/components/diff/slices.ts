/**
 * One hunk at a time: the stream cut into **slices**, one per `j`/`k` stop (a display hunk, or a
 * file shown as a single item). `DiffStream` then shows one slice instead of every row.
 *
 * A slice shows, in stream order: the band row above it (the Guided view's section header), its
 * file's header, its own rows and its file's end cap. Its own rows are its hunk with what leads
 * into it and what trails it:
 *
 * - the gap before the hunk (context lines, the expander), and rows of the host's before it (a
 *   node's label and notes); the first hunk of a file also gets what sits under the file header;
 * - the gap after the hunk, and rows of the host's that say they trail the hunk above them
 *   (`HostRow.trails`, e.g. "shown with … above" labels). The file's last hunk gets everything
 *   up to the end of its file.
 *
 * So the gap between two hunks shows with both (its expander reveals lines on either side), and a
 * label never shows under the hunk before the one it introduces. Rows before the first file (the
 * Guided view's summary card) show with the first slice.
 *
 * A file shown in full (`whole`), or a noise file's diff, is one slice: the whole file, holding
 * all of its stops.
 */
import type { HostRow, StreamLayout, StreamRow } from "./DiffStream";

/** Per hunk header row, the first row after its hunk (see `hunkSpans` in `DiffStream`). */
export type HunkEnds = ReadonlyMap<number, number>;

export interface Slice {
  /** The stops it shows, ascending: hunk header rows, or the header row of a file shown as one
   * item. One, unless the slice is a whole file. */
  stops: number[];
  /** Its first stop. */
  anchor: number;
  /** A file shown in full: it opens on its stop, not at its top. */
  whole: boolean;
  file: number;
  /** Its own rows: `from..to` (exclusive). */
  from: number;
  to: number;
  /** The band row shown above it, or -1. */
  band: number;
  /** Every row it shows, ascending: band row, file header, own rows, end cap. */
  rows: number[];
}

function trails(row: StreamRow | undefined): boolean {
  return !!(row as HostRow | undefined)?.trails;
}

/** The last of ascending `values` at or before `target` (its position), or -1. */
function lastAtOrBefore(values: readonly number[], target: number): number {
  let low = 0;
  let high = values.length - 1;
  let found = -1;
  while (low <= high) {
    const middle = (low + high) >> 1;
    if (values[middle] <= target) {
      found = middle;
      low = middle + 1;
    } else {
      high = middle - 1;
    }
  }
  return found;
}

export function sliceStream(
  layout: StreamLayout,
  bandRows: readonly number[],
  hunkEnds: HunkEnds,
  isDiffRow: (row: StreamRow | undefined) => boolean,
  /** Per file: shown in full, as one slice. */
  whole?: readonly boolean[],
): Slice[] {
  const { rows, fileRows, fileEnds } = layout;
  const bandStarts = bandRows.filter((row) => row >= 0).sort((a, b) => a - b);
  const firstHeader = fileRows.find((row) => row >= 0) ?? rows.length;
  /** Rows before the first band row or file (the summary card). */
  const preamble = Math.min(bandStarts[0] ?? rows.length, firstHeader);
  const slices: Slice[] = [];

  fileRows.forEach((header, file) => {
    const end = fileEnds?.[file] ?? fileRows[file + 1] ?? rows.length;
    // Folded into a band row (a collapsed section): nothing of its own to show.
    if (header < 0 || end <= header || rows[header]?.type !== "file") return;
    const cap = rows[end - 1]?.type === "end" ? end - 1 : -1;
    const bandAt = lastAtOrBefore(bandStarts, header);
    const band = bandAt >= 0 ? bandStarts[bandAt] : -1;
    const add = (stops: number[], from: number, to: number, whole = false) => {
      const shown: number[] = [];
      // What comes before the first file (the summary card) shows with the first slice.
      if (slices.length === 0) for (let row = 0; row < preamble; row++) shown.push(row);
      if (band >= 0) shown.push(band);
      shown.push(header);
      for (let row = from; row < to; row++) shown.push(row);
      if (cap >= to) shown.push(cap);
      slices.push({ stops, anchor: stops[0], whole, file, from, to, band, rows: shown });
    };

    const heads: number[] = [];
    for (let row = header + 1; row < end; row++) if (rows[row]?.type === "hunk") heads.push(row);
    if (heads.length === 0) {
      add([header], header + 1, end);
      return;
    }
    if (whole?.[file]) {
      add(heads, header + 1, end, true);
      return;
    }
    // Between two hunks: rows trailing the first, then the gap (diff rows), then what leads into
    // the second.
    const between = heads.map((head, index) => {
      const next = heads[index + 1];
      if (next === undefined) return null;
      let gap = hunkEnds.get(head) ?? head + 1;
      while (gap < next && !isDiffRow(rows[gap]) && trails(rows[gap])) gap++;
      let lead = gap;
      while (lead < next && isDiffRow(rows[lead])) lead++;
      return { gap, lead };
    });
    heads.forEach((head, index) => {
      const from = index === 0 ? header + 1 : between[index - 1]!.gap;
      const to = between[index]?.lead ?? end;
      add([head], from, to);
    });
  });
  return slices;
}

/** Whether a slice shows `row` as one of its own (or as its anchor). */
function holds(slice: Slice, row: number): boolean {
  return slice.anchor === row || (row >= slice.from && row < slice.to);
}

/**
 * The slice to show for `row`: the current one while it holds it, else the first that does, else
 * the first after it (a file header, a band row), else the last.
 */
export function sliceFor(slices: readonly Slice[], row: number, current: number): number {
  if (slices.length === 0) return -1;
  if (current >= 0 && slices[current] && holds(slices[current], row)) return current;
  const holding = slices.findIndex((slice) => holds(slice, row));
  if (holding >= 0) return holding;
  const after = slices.findIndex((slice) => slice.to > row);
  return after >= 0 ? after : slices.length - 1;
}

/** The slice's stop at or before `row` (its first when there's none). */
export function stopAt(slice: Slice, row: number): number {
  const at = lastAtOrBefore(slice.stops, row);
  return slice.stops[Math.max(0, at)];
}

/** Position of `row` in a slice's rows, or -1. */
export function indexIn(slice: Slice, row: number): number {
  const at = lastAtOrBefore(slice.rows, row);
  return at >= 0 && slice.rows[at] === row ? at : -1;
}

/** The slice's rows within `first..=last`, as positions in its rows; null when there are none. */
export function rangeIn(slice: Slice, first: number, last: number): [number, number] | null {
  const end = lastAtOrBefore(slice.rows, last);
  const start = lastAtOrBefore(slice.rows, first - 1) + 1;
  return start <= end ? [start, end] : null;
}

/**
 * The layout `DiffStream` renders for a slice: its rows only. Files other than the slice's have
 * no rows (headers before it at -1, after it past the end), so the sticky-header logic sees one
 * file; the band keeps only the slice's band row.
 */
export function sliceLayout(
  layout: StreamLayout,
  slice: Slice,
  bandRows: readonly number[] | undefined,
): { layout: StreamLayout; bandRows: number[] | undefined } {
  const rows = slice.rows.map((row) => layout.rows[row]);
  const header = indexIn(slice, layout.fileRows[slice.file]);
  const fileRows = layout.fileRows.map((_, file) =>
    file < slice.file ? -1 : file === slice.file ? header : rows.length,
  );
  const fileEnds = fileRows.map((_, file) => (file < slice.file ? -1 : rows.length));
  return {
    layout: { rows, fileRows, fileEnds },
    bandRows: bandRows?.map((row) => (row >= 0 && row === slice.band ? indexIn(slice, row) : -1)),
  };
}
