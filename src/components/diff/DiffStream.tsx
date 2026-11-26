/**
 * The continuous, virtualized stream of a diff: the one stream both Changes views use. The tree
 * view gives it every file in path order; the Layers view gives it sections (a file within
 * a layer) with rows of its own between them (layer and module headers, node labels, the ordering
 * run's notes), which it draws through `renderHost`.
 *
 * Only the rows in view (plus overscan) are in the DOM. Rows have known heights except code
 * lines (and host rows), which wrap and are measured; estimates are exact for unwrapped lines, so
 * jumps stay accurate on long diffs. Up to three headers stay pinned at the top with
 * `position: sticky`, each right below the previous one:
 *
 * - the **band**, when the host has one: the Layers view's current layer header, pushed
 *   out by the next one;
 * - the header of the **file** the top row belongs to, pushed out once its file ends;
 * - the header of the **display hunk** the top row belongs to (so its eye stays in reach through
 *   a long hunk), pushed out by whatever follows the hunk.
 *
 * When rows are inserted or removed above the viewport (a full-file toggle, a collapsed file,
 * context arriving, a hunk applied or peeked at, drafts and threads), the row at the top stays
 * where it was.
 *
 * **One hunk at a time** (`single`): the stream shows one slice (`slices.ts`), the current stop
 * with its file header and band row (or, for a file shown in full, the whole file), and a footer
 * to step through them. The handle takes the same
 * calls in the whole stream's rows: going to a row or file shows the slice that holds it, so
 * `j`/`k`, `v`, `n`/`p`, the sidebars and jumps to drafts move between slices unchanged.
 */
import { defaultRangeExtractor, useVirtualizer, type Range } from "@tanstack/react-virtual";
import clsx from "clsx";
import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";
import type { Row } from "./model";
import { ROW_HEIGHT, RowView, type RowContext } from "./rows";
import {
  indexIn,
  rangeIn,
  sliceFor,
  sliceLayout,
  sliceStream,
  stopAt,
  type Slice,
} from "./slices";
import { ChevronIcon } from "./icons";
import { IconButton } from "../ui";

/** A row the diff rows don't know, drawn by the host (`renderHost`). */
export interface HostRow {
  type: string;
  key: string;
  /** The file (stream item) it sits before or in, for keeping the scroll position. */
  file: number;
  /** Right after a hunk, it belongs to that hunk (one hunk at a time shows it there) rather than
   * to the next one. */
  trails?: boolean;
}

export type StreamRow = Row | HostRow;

/** What the stream shows. */
export interface StreamLayout {
  rows: readonly StreamRow[];
  /** Row index of each file's header. */
  fileRows: readonly number[];
  /** Per file: the row after its last one, when host rows come between files (otherwise the
   * next file's header). */
  fileEnds?: readonly number[];
}

/** Where `scrollToRow` puts a row: below every pinned header (content), below the band (a file
 * header), or at the very top (a band row). */
export type RowAlign = "content" | "file" | "top";

export interface StreamHandle {
  /** Scroll so a file's header is at the top (below the band). */
  scrollToFile(file: number): void;
  /** Scroll so a row sits just below the pinned headers (or as `align` says), `offset` px
   * lower. */
  scrollToRow(row: number, align?: RowAlign, offset?: number): void;
  /** How far a row starts below the pinned headers now (negative once scrolled under them);
   * null when it isn't laid out. With `scrollToRow(row, "content", offset)`, keeps it in place
   * across a change of layout. */
  rowOffset(row: number): number | null;
  /** The row just below the pinned headers. */
  topRow(): number;
  /** Whether any of rows `first..=last` is in view below the pinned headers. */
  isRangeVisible(first: number, last: number): boolean;
  /**
   * Scroll so a row starts `offset` px below the pinned headers, exactly there: one hunk at a
   * time, in the slice shown when it holds the row (even above its hunk, unlike `scrollToRow`).
   */
  revealRow(row: number, offset: number): void;
  /** The height of the stream below the pinned headers. */
  viewHeight(): number;
  /**
   * Once a change that grows `element` (an expanded thread) has rendered, scroll so it starts
   * below the pinned headers, unless it is already fully in view.
   */
  revealElement(element: HTMLElement): void;
}

/** The host's band: rows pinned above the file header, each until the next one arrives. */
export interface StreamBand {
  height: number;
  /** Row index of each band row (e.g. per section of the Guided flow); -1 for none. */
  rows: readonly number[];
}

const DIFF_ROW_TYPES: ReadonlySet<string> = new Set(Object.keys(ROW_HEIGHT));

/** Space left above an element `revealElement` scrolls to. */
const REVEAL_GAP = 8;

/** One hunk at a time: a whole file opens with this much of it above its hunk (three lines). */
const WHOLE_FILE_ABOVE = 3 * ROW_HEIGHT.line;

export function isDiffRow(row: StreamRow | undefined): row is Row {
  return !!row && DIFF_ROW_TYPES.has(row.type);
}

/** A hunk header of a file shown in full: no height (see the `hunk` row's `compact`). */
function isCompactHunk(row: StreamRow | undefined): boolean {
  return isDiffRow(row) && row.type === "hunk" && !!row.compact;
}

interface Anchor {
  key: string;
  /** A code line's number in the file now: the same line when ⌥ swaps a hunk's lines for the
   * PR's diff or back (`since.ts`), under another key. */
  newLine?: number;
  file: number;
  /** Row start relative to the top of the viewport. */
  offset: number;
}

const OVERSCAN = 12;
/** How much of the stream's end stays in view when scrolled all the way down (with `tail`). */
const TAIL_KEPT = 160;

function isRemovedLine(row: StreamRow | undefined): boolean {
  return row?.type === "line" && (row as Row & { type: "line" }).line.kind === "removed";
}

/** Rows that come and go while reading: removed lines (applying, ⌥ peek), drafts or the
 * comment box (ticket 12) and review threads (ticket 14). The scroll anchor is never one of
 * them. */
function isTransient(row: StreamRow | undefined): boolean {
  return isRemovedLine(row) || row?.type === "draft" || row?.type === "thread";
}

function newLineOf(row: StreamRow | undefined): number | undefined {
  return row?.type === "line" ? ((row as Row & { type: "line" }).line.newLine ?? undefined) : undefined;
}

/** Rows that end a display hunk: nothing after them belongs to the hunk above. */
const OUTSIDE_HUNKS = new Set<Row["type"]>([
  "file",
  "end",
  "expander",
  "loading",
  "notice",
  "error",
]);

/**
 * Per row, the index of the display hunk header it sits under (-1 outside hunks), and per hunk
 * header, the index of the first row after its hunk. Rows of other kinds inside a hunk (a reopened
 * block's rows, comments…) stay in it unless they say they belong to no hunk; host rows (a node
 * label between two hunks) end it.
 */
function hunkSpans(rows: readonly StreamRow[]): {
  headerOf: Int32Array;
  endOf: Map<number, number>;
} {
  const headerOf = new Int32Array(rows.length).fill(-1);
  const endOf = new Map<number, number>();
  let current = -1;
  rows.forEach((row, index) => {
    if (row.type === "hunk") {
      if (current >= 0) endOf.set(current, index);
      current = index;
    } else if (
      current >= 0 &&
      (!isDiffRow(row) ||
        OUTSIDE_HUNKS.has(row.type) ||
        ("hunk" in row && row.hunk === null))
    ) {
      endOf.set(current, index);
      current = -1;
    }
    headerOf[index] = current;
  });
  if (current >= 0) endOf.set(current, rows.length);
  return { headerOf, endOf };
}

/** Rows looked at below the first one in view when picking the hunk header to pin. */
const PIN_LOOKAHEAD = 6;

/** The last of ascending `starts` at or before `index` (its position in `starts`), or -1. */
function lastAtOrBefore(starts: readonly number[], index: number): number {
  let low = 0;
  let high = starts.length - 1;
  let found = -1;
  while (low <= high) {
    const middle = (low + high) >> 1;
    if (starts[middle] <= index) {
      found = middle;
      low = middle + 1;
    } else {
      high = middle - 1;
    }
  }
  return found;
}

interface StreamProps {
  model: StreamLayout;
  context: RowContext;
  /** Draws a host row; `pinned` for a band row pinned at the top. */
  renderHost?: (row: HostRow, pinned: boolean) => ReactNode;
  /** A host row's estimated height (it's measured once rendered). */
  estimateHost?: (row: HostRow) => number;
  band?: StreamBand;
  /** Room after the last row, so the last rows can reach the top too. */
  tail?: boolean;
  /** What the row at the top stands for (default: its file); told on change. */
  activeAt?: (row: number) => number;
  onActiveChange: (active: number) => void;
}

/** One hunk at a time, from `useReviewStream`'s `streamProps`. */
export interface SingleProps {
  /** Show one stop (hunk) at a time. */
  single?: boolean;
  /** One hunk at a time: the slice shown changed; `row` is its stop's row. */
  onShown?: (row: number) => void;
  /** The footer's numbers: per file (stream item), per hunk of its own, its number among the
   * PR's `total` hunks in reading order (0 for none). They don't change as files collapse once
   * applied or show in full. */
  hunkNumbers?: { perItem: readonly (readonly number[])[]; total: number };
  /** One hunk at a time: the rows of the slice shown (ascending), and whether it's a whole file;
   * null when every hunk shows. Told on change. */
  onSlice?: (slice: ShownSlice | null) => void;
}

/** What one hunk at a time shows, in the whole stream's rows. */
export interface ShownSlice {
  rows: readonly number[];
  whole: boolean;
}

/** Under a slice's rows: which of the PR's hunks it shows, and buttons to step through. */
function SliceFooter({
  from,
  to,
  total,
  first,
  last,
  onStep,
}: {
  /** The hunks it shows, 1-based, among the PR's `total` in reading order. */
  from: number;
  to: number;
  total: number;
  /** The first or last slice. */
  first: boolean;
  last: boolean;
  onStep: (step: number) => void;
}) {
  return (
    <div className="flex select-none items-center justify-center gap-1 py-3 text-xs tabular-nums text-subtle">
      <IconButton label="Previous (k)" disabled={first} onClick={() => onStep(-1)}>
        <ChevronIcon className="rotate-180" />
      </IconButton>
      <span className="min-w-16 text-center">
        {to > from ? `${from}–${to}` : from} of {total}
      </span>
      <IconButton label="Next (j)" disabled={last} onClick={() => onStep(1)}>
        <ChevronIcon />
      </IconButton>
    </div>
  );
}

/** The stop shown, by its row's key: rows are rebuilt (applying, context), keys stay. */
interface Shown {
  key: string;
  file: number;
}

/** Where to scroll in a slice: a row, placed as `scrollToRow` places it. */
interface Place {
  row: number;
  align: RowAlign;
  offset: number;
}

export const DiffStream = forwardRef<StreamHandle, StreamProps & SingleProps>(function DiffStream(
  { single = false, onShown, hunkNumbers, onSlice, ...props },
  ref,
) {
  const { model, band, activeAt, context } = props;
  const inner = useRef<StreamHandle>(null);
  const hunkEnds = useMemo(() => (single ? hunkSpans(model.rows).endOf : null), [single, model]);
  // Files shown in full are one slice each, and so is a noise file with its diff shown: it's one
  // item (one block, viewed at once), so its hunks show together.
  const whole = useMemo(
    () => context.fullFile.map((full, index) => full || !!context.files[index]?.noise),
    [context.fullFile, context.files],
  );
  const slices = useMemo(
    () => (hunkEnds ? sliceStream(model, band?.rows ?? [], hunkEnds, isDiffRow, whole) : []),
    [hunkEnds, model, band, whole],
  );

  const [shown, setShown] = useState<Shown | null>(null);
  /** The row at the top of the whole stream, last seen: where one hunk at a time starts. */
  const lastTop = useRef(0);
  /** Where to scroll once a newly shown slice has rendered. */
  const pending = useRef<Place | null>(null);

  // The stop to show and its slice: the stop shown before (by key), else the first of its file
  // (or of the next file with one: its rows went away, e.g. a folded section), else, on switching
  // to one hunk at a time, the one at the top of the whole stream as last seen.
  const { current, stopRow } = useMemo(() => {
    if (slices.length === 0) return { current: -1, stopRow: -1 };
    const at = (index: number, row: number) => ({ current: index, stopRow: stopAt(slices[index], row) });
    if (!shown) {
      const index = Math.max(0, sliceFor(slices, lastTop.current, -1));
      return at(index, lastTop.current);
    }
    const row = model.rows.findIndex((row) => row.key === shown.key);
    if (row >= 0) {
      const index = sliceFor(slices, row, -1);
      if (index >= 0) return at(index, slices[index].stops.includes(row) ? row : -1);
    }
    const index = slices.findIndex((slice) => slice.file >= shown.file);
    return at(index >= 0 ? index : slices.length - 1, -1);
  }, [slices, model, shown]);
  const slice: Slice | null = slices[current] ?? null;
  const shownKey = slice ? (model.rows[stopRow]?.key ?? null) : null;
  const sliceKey = slice ? (model.rows[slice.anchor]?.key ?? null) : null;

  const sliced = useMemo(
    () => (slice ? sliceLayout(model, slice, band?.rows) : null),
    [model, slice, band],
  );
  const sliceBand = useMemo(
    () => (band && sliced?.bandRows ? { height: band.height, rows: sliced.bandRows } : band),
    [band, sliced],
  );

  // Each time the stop shown changes: remember it, and tell the host (it focuses that stop).
  const lastShown = useRef<Shown | null>(null);
  useLayoutEffect(() => {
    if (!slice || !shownKey) return;
    if (shown?.key !== shownKey) setShown({ key: shownKey, file: slice.file });
    lastShown.current = { key: shownKey, file: slice.file };
  }, [shownKey]);
  const onShownRef = useRef(onShown);
  onShownRef.current = onShown;
  useEffect(() => {
    if (slice) onShownRef.current?.(stopRow);
  }, [shownKey]);
  // The rows shown (for ⌘F, which searches only them one hunk at a time).
  const onSliceRef = useRef(onSlice);
  onSliceRef.current = onSlice;
  useLayoutEffect(() => {
    onSliceRef.current?.(slice ? { rows: slice.rows, whole: slice.whole } : null);
  }, [slice]);

  // Each time another slice shows: scroll to where `show` was asked to, else to the stop (a
  // whole file opens on its hunk, not at its top).
  useLayoutEffect(() => {
    if (!slice) return;
    const target =
      pending.current ??
      (stopRow !== slice.anchor || slice.whole
        ? { row: stopRow, align: "content" as const, offset: WHOLE_FILE_ABOVE }
        : null);
    pending.current = null;
    if (target) {
      const at = indexIn(slice, target.row);
      if (at >= 0) inner.current?.scrollToRow(at, target.align, target.offset);
    }
  }, [sliceKey]);

  // Back to the whole stream: start where the slice was. Into one hunk at a time: start at the
  // row at the top (`lastTop`).
  const wasSingle = useRef(single);
  useLayoutEffect(() => {
    if (wasSingle.current === single) return;
    wasSingle.current = single;
    if (single) return;
    setShown(null);
    const last = lastShown.current;
    const row = last ? model.rows.findIndex((row) => row.key === last.key) : -1;
    if (row < 0) return;
    if (model.rows[row]?.type === "file") inner.current?.scrollToFile(last!.file);
    else inner.current?.scrollToRow(row);
  }, [single]);

  /**
   * Show slice `target` at `row` (its first stop when null): the stop holding the row. It scrolls
   * to the row when that's below the stop, or to the stop when it isn't the slice's first or the
   * slice is a whole file, `offset` px lower; else to the slice's top.
   */
  const show = useCallback(
    (target: number, row: number | null, align: RowAlign = "content", offset?: number) => {
      const next = slices[target];
      if (!next) return;
      const stop = row === null ? next.anchor : stopAt(next, row);
      const goal = row !== null && row > stop && indexIn(next, row) >= 0 ? row : stop;
      const place: Place | null =
        goal !== next.anchor || next.whole || offset !== undefined
          ? {
              row: goal,
              align,
              offset: offset ?? (goal === stop && next.whole ? WHOLE_FILE_ABOVE : 0),
            }
          : null;
      const key = model.rows[stop]?.key ?? "";
      if (target !== current) {
        pending.current = place;
        setShown({ key, file: next.file });
        return;
      }
      if (stop !== stopRow) setShown({ key, file: next.file });
      const handle = inner.current;
      if (place) handle?.scrollToRow(indexIn(next, place.row), place.align, place.offset);
      else handle?.scrollToRow(0, "top");
    },
    [slices, current, stopRow, model],
  );

  useImperativeHandle(
    ref,
    (): StreamHandle =>
      slice
        ? {
            scrollToFile: (file) => {
              const header = model.fileRows[file];
              if (header !== undefined) show(sliceFor(slices, header, -1), null);
            },
            scrollToRow: (row, align, offset) =>
              show(sliceFor(slices, row, current), row, align, offset),
            rowOffset: (row) => {
              const at = indexIn(slice, row);
              return at < 0 ? null : (inner.current?.rowOffset(at) ?? null);
            },
            topRow: () => slice.rows[inner.current?.topRow() ?? 0] ?? slice.anchor,
            isRangeVisible: (first, last) => {
              const range = rangeIn(slice, first, last);
              return !!range && !!inner.current?.isRangeVisible(range[0], range[1]);
            },
            revealElement: (element) => inner.current?.revealElement(element),
            revealRow: (row, offset) => {
              const at = indexIn(slice, row);
              if (at >= 0) inner.current?.revealRow(at, offset);
              else show(sliceFor(slices, row, current), row, "content", offset);
            },
            viewHeight: () => inner.current?.viewHeight() ?? 0,
          }
        : {
            scrollToFile: (file) => inner.current?.scrollToFile(file),
            scrollToRow: (row, align, offset) => inner.current?.scrollToRow(row, align, offset),
            rowOffset: (row) => inner.current?.rowOffset(row) ?? null,
            topRow: () => inner.current?.topRow() ?? 0,
            isRangeVisible: (first, last) => !!inner.current?.isRangeVisible(first, last),
            revealElement: (element) => inner.current?.revealElement(element),
            revealRow: (row, offset) => inner.current?.revealRow(row, offset),
            viewHeight: () => inner.current?.viewHeight() ?? 0,
          },
    [slice, slices, current, model, show],
  );

  if (!slice || !sliced) {
    return (
      <StreamView
        key="all"
        ref={inner}
        {...props}
        onTopRow={(row) => {
          lastTop.current = row;
        }}
      />
    );
  }
  return (
    <StreamView
      key={`slice:${sliceKey}`}
      ref={inner}
      {...props}
      model={sliced.layout}
      band={sliceBand}
      tail={false}
      activeAt={(row) => {
        const at = slice.rows[row] ?? slice.anchor;
        return activeAt ? activeAt(at) : (model.rows[at]?.file ?? 0);
      }}
      footer={
        <SliceFooter
          {...footerRange(slice, model, hunkNumbers?.perItem[slice.file] ?? [])}
          total={hunkNumbers?.total ?? slices.length}
          first={current === 0}
          last={current === slices.length - 1}
          onStep={(step) => show(current + step, null)}
        />
      }
    />
  );
});

/** The numbers of the hunks a slice shows (`numbers`: its file's, per hunk of its own): its
 * hunk's (or the last counted one before it), or the range of its file's (a whole file, or one
 * shown as a single item). */
function footerRange(
  slice: Slice,
  model: StreamLayout,
  numbers: readonly number[],
): { from: number; to: number } {
  const anchor = model.rows[slice.anchor];
  if (!slice.whole && anchor?.type === "hunk") {
    const hunk = (anchor as Row & { type: "hunk" }).hunk;
    let number = 0;
    for (let at = hunk; at >= 0 && number === 0; at--) number = numbers[at] ?? 0;
    return { from: Math.max(1, number), to: Math.max(1, number) };
  }
  const counted = numbers.filter((number) => number > 0);
  if (counted.length === 0) return { from: 1, to: 1 };
  return { from: Math.min(...counted), to: Math.max(...counted) };
}

const StreamView = forwardRef<
  StreamHandle,
  StreamProps & {
    /** Below the rows, inside the scroller. */
    footer?: ReactNode;
    /** The row at the top changed (under the pinned headers). */
    onTopRow?: (row: number) => void;
  }
>(function StreamView(
  {
    model,
    context,
    renderHost,
    estimateHost,
    band,
    tail,
    activeAt,
    onActiveChange,
    footer,
    onTopRow,
  },
  ref,
) {
  const { rows, fileRows, fileEnds } = model;
  const bandHeight = band?.height ?? 0;
  /** Below the band and the file header. */
  const pinnedHeight = bandHeight + ROW_HEIGHT.file;
  const scrollRef = useRef<HTMLDivElement>(null);
  const hunks = useMemo(() => hunkSpans(rows), [rows]);
  const bandStarts = useMemo(
    () => (band ? band.rows.filter((row) => row >= 0).sort((a, b) => a - b) : []),
    [band],
  );
  const bandSet = useMemo(() => new Set(bandStarts), [bandStarts]);
  const fileEnd = useCallback(
    (file: number) => fileEnds?.[file] ?? fileRows[file + 1] ?? rows.length,
    [fileEnds, fileRows, rows.length],
  );
  /** The file whose rows hold `index`, or -1 (a host row between files). */
  const fileAt = useCallback(
    (index: number) => {
      const file = lastAtOrBefore(fileRows, index);
      return file >= 0 && index < fileEnd(file) ? file : -1;
    },
    [fileRows, fileEnd],
  );

  // Room after the last row (with `tail`), so the last rows can reach the top too.
  const [viewportHeight, setViewportHeight] = useState(0);
  useLayoutEffect(() => {
    const element = scrollRef.current;
    if (!element || !tail) return;
    setViewportHeight(element.clientHeight);
    const observer = new ResizeObserver(() => setViewportHeight(element.clientHeight));
    observer.observe(element);
    return () => observer.disconnect();
  }, [tail]);
  const tailRoom = tail ? Math.max(0, viewportHeight - pinnedHeight - TAIL_KEPT) : 0;

  const rangeExtractor = useCallback(
    (range: Range) => {
      const indexes = defaultRangeExtractor(range);
      const add = (index: number) => {
        if (index >= 0 && !indexes.includes(index)) indexes.push(index);
      };
      // The rows that may get pinned (which ones is decided once rows are measured): the band
      // row above the top, and the file and hunk headers of the first rows in view.
      const bandAt = lastAtOrBefore(bandStarts, range.startIndex);
      if (bandAt >= 0) add(bandStarts[bandAt]);
      const last = Math.min(range.endIndex, range.startIndex + PIN_LOOKAHEAD);
      for (let index = range.startIndex; index <= last; index++) {
        const file = lastAtOrBefore(fileRows, index);
        if (file >= 0) add(fileRows[file]);
        add(hunks.headerOf[index] ?? -1);
      }
      return indexes.sort((a, b) => a - b);
    },
    [bandStarts, fileRows, hunks],
  );

  const estimateSize = useCallback(
    (index: number) => {
      const row = rows[index];
      if (!row) return ROW_HEIGHT.line;
      if (!isDiffRow(row)) return estimateHost?.(row) ?? ROW_HEIGHT.line;
      if (row.type === "loading") {
        return Math.max(ROW_HEIGHT.expander, row.lines * ROW_HEIGHT.line);
      }
      if (isCompactHunk(row)) return 0;
      return ROW_HEIGHT[row.type];
    },
    [rows, estimateHost],
  );

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize,
    getItemKey: useCallback((index: number) => rows[index]?.key ?? index, [rows]),
    rangeExtractor,
    overscan: OVERSCAN,
  });

  const items = virtualizer.getVirtualItems();
  const scrollOffset = virtualizer.scrollOffset ?? 0;
  const startOf = (index: number | undefined) =>
    index === undefined || index < 0 ? undefined : virtualizer.measurementsCache[index]?.start;

  // What the row at the top (under the pinned headers, a pixel in) stands for.
  const top = virtualizer.getVirtualItemForOffset(scrollOffset + pinnedHeight + 1);
  const active = top ? (activeAt ? activeAt(top.index) : (rows[top.index]?.file ?? 0)) : 0;
  useEffect(() => onActiveChange(active), [active, onActiveChange]);
  const topIndex = top?.index ?? 0;
  const onTopRowRef = useRef(onTopRow);
  onTopRowRef.current = onTopRow;
  useEffect(() => onTopRowRef.current?.(topIndex), [topIndex]);

  // Keep the row at the top in place when rows change elsewhere, then remember the new anchor.
  const anchorRef = useRef<Anchor | null>(null);
  const anchoredRowsRef = useRef(rows);
  useLayoutEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    if (anchoredRowsRef.current !== rows) {
      anchoredRowsRef.current = rows;
      const anchor = anchorRef.current;
      if (anchor) {
        let index = rows.findIndex((row) => row.key === anchor.key);
        let offset = anchor.offset;
        // A hunk swapped what changed since you viewed it for the PR's diff, or back (⌥): the
        // same line in the other one.
        if (index < 0 && anchor.newLine !== undefined) {
          index = rows.findIndex(
            (row) => row.file === anchor.file && newLineOf(row) === anchor.newLine,
          );
        }
        // Loaded context replaces its placeholder, starting with the same line.
        const loading = /^(\d+)l(\d+)$/.exec(anchor.key);
        if (index < 0 && loading) {
          index = rows.findIndex((row) => row.key === `${loading[1]}c${loading[2]}`);
        }
        // The row is gone (its file was collapsed): show that file from its header, or from its
        // band row when the band folded it away (a collapsed layer).
        if (index < 0) {
          index = fileRows[anchor.file] ?? -1;
          offset = bandSet.has(index) ? 0 : bandHeight;
        }
        const start = index >= 0 ? virtualizer.measurementsCache[index]?.start : undefined;
        if (start !== undefined && Math.abs(element.scrollTop - (start - offset)) >= 1) {
          element.scrollTop = Math.max(0, start - offset);
        }
      }
    }
    const offsetNow = element.scrollTop;
    let item = virtualizer.getVirtualItemForOffset(offsetNow + pinnedHeight);
    // Removed lines come and go as hunks are applied or peeked at (⌥): anchor on the next row
    // that stays.
    if (item) {
      let index = item.index;
      while (index < rows.length - 1 && isTransient(rows[index])) index++;
      item = virtualizer.measurementsCache[index] ?? item;
    }
    // Anchoring on an expander would hide the lines it reveals above itself.
    if (item && rows[item.index]?.type === "expander" && item.index > 0) {
      let index = item.index - 1;
      while (index > 0 && isTransient(rows[index])) index--;
      item = virtualizer.measurementsCache[index];
    }
    const row = item ? rows[item.index] : undefined;
    anchorRef.current =
      item && row
        ? {
            key: row.key,
            newLine: newLineOf(row),
            file: row.file,
            offset: item.start - offsetNow,
          }
        : null;
  });

  useImperativeHandle(ref, () => {
    // Positions further away are estimates until those rows render, so settle once more after
    // the first jump has rendered (and measured) the rows around the target.
    const scrollToOffsetOf = (row: number | undefined, below: number) => {
      if (row === undefined || row < 0) return;
      const go = () => {
        const start = virtualizer.measurementsCache[row]?.start;
        if (start !== undefined) virtualizer.scrollToOffset(Math.max(0, start - below));
      };
      go();
      requestAnimationFrame(go);
    };
    return {
      scrollToFile: (file) => scrollToOffsetOf(fileRows[file], bandHeight),
      scrollToRow: (row, align = "content", offset = 0) =>
        scrollToOffsetOf(
          row,
          (align === "top" ? 0 : align === "file" ? bandHeight : pinnedHeight) + offset,
        ),
      rowOffset: (row) => {
        const start = virtualizer.measurementsCache[row]?.start;
        const element = scrollRef.current;
        if (start === undefined || !element) return null;
        return start - element.scrollTop - pinnedHeight;
      },
      // Read the element's offset, not the virtualizer's: it already reflects a jump made by
      // the previous key press, before the scroll event arrives.
      topRow: () => {
        const offset = scrollRef.current?.scrollTop ?? 0;
        return virtualizer.getVirtualItemForOffset(offset + pinnedHeight)?.index ?? 0;
      },
      isRangeVisible: (first, last) => {
        const start = virtualizer.measurementsCache[first]?.start;
        const end = virtualizer.measurementsCache[last]?.end;
        const element = scrollRef.current;
        if (start === undefined || end === undefined || !element) return false;
        const offset = element.scrollTop;
        return end > offset + pinnedHeight && start < offset + element.clientHeight;
      },
      revealElement: (element) => {
        // Two frames: the first lays out the grown row, the second runs after the virtualizer
        // measured it (it may move the scroll position for a row that starts above the top).
        requestAnimationFrame(() =>
          requestAnimationFrame(() => {
            const scroller = scrollRef.current;
            if (!scroller || !element.isConnected) return;
            // Below the file header and the hunk header that pins under it.
            const clear = pinnedHeight + ROW_HEIGHT.hunk;
            const view = scroller.getBoundingClientRect();
            const box = element.getBoundingClientRect();
            const top = box.top - view.top;
            if (top >= clear && box.bottom - view.top <= scroller.clientHeight) return;
            virtualizer.scrollToOffset(Math.max(0, scroller.scrollTop + top - clear - REVEAL_GAP));
          }),
        );
      },
      revealRow: (row, offset) => scrollToOffsetOf(row, pinnedHeight + offset),
      viewHeight: () => Math.max(0, (scrollRef.current?.clientHeight ?? 0) - pinnedHeight),
    };
  }, [virtualizer, fileRows, bandHeight, pinnedHeight]);

  // The band: the band row at or above the top, pushed up by the next one as it arrives.
  const atTop = virtualizer.getVirtualItemForOffset(scrollOffset);
  const bandAt = atTop ? lastAtOrBefore(bandStarts, atTop.index) : -1;
  const pinnedBand = bandAt >= 0 ? bandStarts[bandAt] : -1;
  const nextBandStart = startOf(bandStarts[bandAt + 1]);
  const bandPush =
    pinnedBand >= 0 && nextBandStart !== undefined
      ? Math.min(0, nextBandStart - (scrollOffset + bandHeight))
      : 0;

  // The file: the one holding the row just below the band, once its header went under the band;
  // its end pushes it up.
  const underBand = virtualizer.getVirtualItemForOffset(scrollOffset + bandHeight);
  const pinnedFile = underBand ? fileAt(underBand.index) : -1;
  const pinnedFileStart = startOf(fileRows[pinnedFile]);
  const sticky =
    pinnedFile >= 0 &&
    pinnedFileStart !== undefined &&
    pinnedFileStart <= scrollOffset + bandHeight
      ? fileRows[pinnedFile]
      : -1;
  const endStart = sticky >= 0 ? startOf(fileEnd(pinnedFile)) : undefined;
  const push =
    sticky >= 0
      ? Math.min(0, (endStart ?? virtualizer.getTotalSize()) - (scrollOffset + pinnedHeight))
      : 0;

  // The hunk the top row belongs to keeps its header pinned below the file header once that
  // header scrolled under it; whatever follows the hunk pushes it up.
  const pinLine = scrollOffset + pinnedHeight;
  const topHeader = top && sticky >= 0 ? (hunks.headerOf[top.index] ?? -1) : -1;
  const topHeaderStart = startOf(topHeader);
  const topHeaderRow = rows[topHeader];
  const stickyHunk =
    topHeaderStart !== undefined &&
    topHeaderStart < pinLine &&
    topHeaderRow?.file === pinnedFile &&
    // A file shown in full has no hunk headers to pin.
    !isCompactHunk(topHeaderRow)
      ? topHeader
      : -1;
  const hunkEnd = stickyHunk >= 0 ? hunks.endOf.get(stickyHunk) : undefined;
  const hunkEndStart = startOf(hunkEnd);
  const hunkPush =
    hunkEndStart !== undefined ? Math.min(0, hunkEndStart - (pinLine + ROW_HEIGHT.hunk)) : 0;
  // Pinned rows come first, in order: each sits in the flow right below the previous one.
  const rank = (index: number) =>
    index === pinnedBand ? 3 : index === sticky ? 2 : index === stickyHunk ? 1 : 0;
  const ordered = [...items].sort((a, b) => rank(b.index) - rank(a.index) || a.index - b.index);

  return (
    <div ref={scrollRef} className="h-full overflow-y-auto overflow-x-hidden" data-diff-stream>
      <div className="relative w-full" style={{ height: virtualizer.getTotalSize() + tailRoom }}>
        {ordered.map((item) => {
          const row = rows[item.index];
          if (!row) return null;
          const isBand = item.index === pinnedBand;
          const pinned = item.index === sticky && row.type === "file";
          const pinnedHunk = item.index === stickyHunk && row.type === "hunk";
          const style: CSSProperties = isBand
            ? { position: "sticky", top: bandPush, zIndex: 4 }
            : pinned
              ? { position: "sticky", top: bandHeight + push, zIndex: 3 }
              : pinnedHunk
                ? {
                    position: "sticky",
                    top: pinnedHeight + Math.min(push, hunkPush),
                    zIndex: 2,
                    boxShadow: "0 2px 3px rgb(0 0 0 / 0.05)",
                  }
                : {
                    position: "absolute",
                    transform: `translateY(${item.start}px)`,
                    zIndex:
                      row.type === "file" || bandSet.has(item.index)
                        ? 2
                        : // A compact hunk header's eye sits over the line below it.
                          isCompactHunk(row)
                          ? 1
                          : undefined,
                  };
          return (
            <div
              key={item.key}
              data-index={item.index}
              data-key={row.key}
              ref={virtualizer.measureElement}
              className={clsx("left-0 top-0 w-full", pinnedHunk && "bg-window")}
              style={style}
            >
              {isDiffRow(row) ? (
                <RowView
                  row={row}
                  context={context}
                  pinned={pinned && item.start < scrollOffset + bandHeight}
                />
              ) : (
                renderHost?.(row, isBand && item.start < scrollOffset)
              )}
            </div>
          );
        })}
      </div>
      {footer}
    </div>
  );
});
