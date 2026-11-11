/**
 * The continuous, virtualized stream of every file of a diff.
 *
 * Only the rows in view (plus overscan) are in the DOM. Rows have known heights except code
 * lines, which wrap and are measured; estimates are exact for unwrapped lines, so jumps stay
 * accurate on long diffs. The header of the file at the top is kept in the DOM and pinned with
 * `position: sticky`, and the next file's header pushes it out. When rows are inserted or removed
 * above the viewport (a full-file toggle, a collapsed file, context arriving, a hunk applied or
 * peeked at), the row at the top stays where it was.
 */
import { defaultRangeExtractor, useVirtualizer, type Range } from "@tanstack/react-virtual";
import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
} from "react";
import type { Row, StreamModel } from "./model";
import { ROW_HEIGHT, RowView, type RowContext } from "./rows";

export interface StreamHandle {
  /** Scroll so a file's header is at the top. */
  scrollToFile(fileRow: number): void;
  /** Scroll so a row sits just below the pinned file header. */
  scrollToRow(row: number): void;
  /** The row just below the pinned file header. */
  topRow(): number;
  /** Whether any of rows `first..=last` is in view below the pinned header. */
  isRangeVisible(first: number, last: number): boolean;
}

interface Anchor {
  key: string;
  file: number;
  /** Row start relative to the top of the viewport. */
  offset: number;
}

const OVERSCAN = 12;

function estimate(row: Row | undefined): number {
  if (!row) return ROW_HEIGHT.line;
  if (row.type === "loading") return Math.max(ROW_HEIGHT.expander, row.lines * ROW_HEIGHT.line);
  return ROW_HEIGHT[row.type];
}

function isRemovedLine(row: Row | undefined): boolean {
  return row?.type === "line" && row.line.kind === "removed";
}

/** Rows that come and go while reading: removed lines (applying, ⌥ peek) and drafts or the
 * comment box (ticket 12). The scroll anchor is never one of them. */
function isTransient(row: Row | undefined): boolean {
  return isRemovedLine(row) || row?.type === "draft";
}

/** The last file header at or before `index`. */
function fileRowAt(fileRows: number[], index: number): number {
  let low = 0;
  let high = fileRows.length - 1;
  let found = -1;
  while (low <= high) {
    const middle = (low + high) >> 1;
    if (fileRows[middle] <= index) {
      found = middle;
      low = middle + 1;
    } else {
      high = middle - 1;
    }
  }
  return found;
}

export const DiffStream = forwardRef<
  StreamHandle,
  {
    model: StreamModel;
    context: RowContext;
    onActiveFileChange: (file: number) => void;
  }
>(function DiffStream({ model, context, onActiveFileChange }, ref) {
  const { rows, fileRows } = model;
  const scrollRef = useRef<HTMLDivElement>(null);
  const stickyRef = useRef(-1);

  const rangeExtractor = useCallback(
    (range: Range) => {
      const file = fileRowAt(fileRows, range.startIndex);
      const sticky = file >= 0 ? fileRows[file] : -1;
      stickyRef.current = sticky;
      const indexes = defaultRangeExtractor(range);
      if (sticky >= 0 && !indexes.includes(sticky)) indexes.unshift(sticky);
      return indexes;
    },
    [fileRows],
  );

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: useCallback((index: number) => estimate(rows[index]), [rows]),
    getItemKey: useCallback((index: number) => rows[index]?.key ?? index, [rows]),
    rangeExtractor,
    overscan: OVERSCAN,
  });

  const items = virtualizer.getVirtualItems();
  const scrollOffset = virtualizer.scrollOffset ?? 0;
  const top = virtualizer.getVirtualItemForOffset(scrollOffset + ROW_HEIGHT.file);
  const activeFile = top ? (rows[top.index]?.file ?? 0) : 0;

  useEffect(() => onActiveFileChange(activeFile), [activeFile, onActiveFileChange]);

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
        // Loaded context replaces its placeholder, starting with the same line.
        const loading = /^(\d+)l(\d+)$/.exec(anchor.key);
        if (index < 0 && loading) {
          index = rows.findIndex((row) => row.key === `${loading[1]}c${loading[2]}`);
        }
        // The row is gone (its file was collapsed): show that file from its header.
        if (index < 0) {
          index = fileRows[anchor.file] ?? -1;
          offset = 0;
        }
        const start = index >= 0 ? virtualizer.measurementsCache[index]?.start : undefined;
        if (start !== undefined && Math.abs(element.scrollTop - (start - offset)) >= 1) {
          element.scrollTop = Math.max(0, start - offset);
        }
      }
    }
    const offsetNow = element.scrollTop;
    let item = virtualizer.getVirtualItemForOffset(offsetNow + ROW_HEIGHT.file);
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
      item && row ? { key: row.key, file: row.file, offset: item.start - offsetNow } : null;
  });

  useImperativeHandle(ref, () => {
    // Positions further away are estimates until those rows render, so settle once more after
    // the first jump has rendered (and measured) the rows around the target.
    const scrollToOffsetOf = (row: number, below: number) => {
      const go = () => {
        const start = virtualizer.measurementsCache[row]?.start;
        if (start !== undefined) virtualizer.scrollToOffset(Math.max(0, start - below));
      };
      go();
      requestAnimationFrame(go);
    };
    return {
      scrollToFile: (fileRow) => scrollToOffsetOf(fileRow, 0),
      scrollToRow: (row) => scrollToOffsetOf(row, ROW_HEIGHT.file),
      // Read the element's offset, not the virtualizer's: it already reflects a jump made by
      // the previous key press, before the scroll event arrives.
      topRow: () => {
        const offset = scrollRef.current?.scrollTop ?? 0;
        return virtualizer.getVirtualItemForOffset(offset + ROW_HEIGHT.file)?.index ?? 0;
      },
      isRangeVisible: (first, last) => {
        const start = virtualizer.measurementsCache[first]?.start;
        const end = virtualizer.measurementsCache[last]?.end;
        const element = scrollRef.current;
        if (start === undefined || end === undefined || !element) return false;
        const offset = element.scrollTop;
        return end > offset + ROW_HEIGHT.file && start < offset + element.clientHeight;
      },
    };
  }, [virtualizer]);

  // The next file's header pushes the pinned one up as it arrives.
  const sticky = stickyRef.current;
  const stickyFile = sticky >= 0 ? rows[sticky]?.file : undefined;
  const nextHeader = stickyFile !== undefined ? fileRows[stickyFile + 1] : undefined;
  const nextStart =
    nextHeader !== undefined ? virtualizer.measurementsCache[nextHeader]?.start : undefined;
  const push =
    nextStart !== undefined ? Math.min(0, nextStart - (scrollOffset + ROW_HEIGHT.file)) : 0;

  return (
    <div ref={scrollRef} className="h-full overflow-y-auto overflow-x-hidden" data-diff-stream>
      <div className="relative w-full" style={{ height: virtualizer.getTotalSize() }}>
        {items.map((item) => {
          const row = rows[item.index];
          if (!row) return null;
          const pinned = item.index === sticky && row.type === "file";
          return (
            <div
              key={item.key}
              data-index={item.index}
              ref={virtualizer.measureElement}
              className="left-0 top-0 w-full"
              style={
                pinned
                  ? { position: "sticky", top: push, zIndex: 3 }
                  : {
                      position: "absolute",
                      transform: `translateY(${item.start}px)`,
                      zIndex: row.type === "file" ? 2 : undefined,
                    }
              }
            >
              <RowView row={row} context={context} pinned={pinned && item.start < scrollOffset} />
            </div>
          );
        })}
      </div>
    </div>
  );
});
