/**
 * The top-to-bottom stream: one continuous, virtualized list of layer headers, module headers,
 * node labels and the diff viewer's file and hunk rows (see `model.ts`).
 *
 * Like the tree view's stream, only rows in view (plus overscan) are in the DOM, code lines are
 * measured, and the row at the top stays put when rows change above it. Two headers stay pinned
 * at the top: the current layer's, which doubles as the breadcrumb of the node in view
 * (`Layer 2/4 · application · payroll › ShiftCalculator.compute`), and below it the current
 * file's. They're drawn in a zero-height sticky strip inside the scroll container (so the wheel
 * still scrolls over them), and the next layer or file pushes them up as it arrives.
 */
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { ROW_HEIGHT, RowView, type RowContext } from "../diff/rows";
import {
  LAYER_ROW_HEIGHT,
  MODULE_ROW_HEIGHT,
  NODE_ROW_HEIGHT,
  OVERLAY_ROW_ESTIMATE,
  layerAt,
  nodeAt,
  sectionAt,
  type OverlayRow,
  type Section,
  type StructureModel,
  type StructureRow,
} from "./model";

export interface StructureStreamHandle {
  /** Scroll so a section's file header sits just below the pinned layer header. */
  scrollToFile(section: number): void;
  /** Scroll so a node's label (or its file's header, for a node without one) is at the top. */
  scrollToNode(node: number): void;
  /** Scroll so a row sits just below the pinned headers. */
  scrollToRow(row: number): void;
  /** Scroll so a layer's header is at the top. */
  scrollToLayer(layer: number): void;
  /** The row just below the pinned headers. */
  topRow(): number;
  /** Whether any of rows `first..=last` is in view below the pinned headers. */
  isRangeVisible(first: number, last: number): boolean;
}

/** Height covered by the pinned headers. */
const PINNED = LAYER_ROW_HEIGHT + ROW_HEIGHT.file;
const OVERSCAN = 12;
/** How much of the stream's end stays in view when scrolled all the way down. */
const TAIL_KEPT = 160;

function estimate(row: StructureRow | undefined): number {
  if (!row) return ROW_HEIGHT.line;
  switch (row.type) {
    case "layer":
      return LAYER_ROW_HEIGHT;
    case "module":
      return MODULE_ROW_HEIGHT;
    case "node":
      return NODE_ROW_HEIGHT;
    case "loading":
      return Math.max(ROW_HEIGHT.expander, row.lines * ROW_HEIGHT.line);
    case "summary":
    case "layerIntro":
    case "transition":
    case "nodeNotes":
      return OVERLAY_ROW_ESTIMATE[row.type];
    default:
      return ROW_HEIGHT[row.type];
  }
}

function isRemovedLine(row: StructureRow | undefined): boolean {
  return row?.type === "line" && row.line.kind === "removed";
}

interface Anchor {
  key: string;
  file: number;
  offset: number;
}

export const StructureStream = forwardRef<
  StructureStreamHandle,
  {
    model: StructureModel;
    sections: Section[];
    context: RowContext;
    /** A layer header. The pinned one gets the node in view for its breadcrumb (which may be in
     * the next layer, while that pushes it up); the others get -1. */
    renderLayer: (layer: number, pinned: boolean, node: number) => ReactNode;
    renderModule: (layer: number, module: number) => ReactNode;
    renderNode: (node: number) => ReactNode;
    /** The ordering run's rows (summary, narratives, transitions, notes). */
    renderOverlay?: (row: OverlayRow) => ReactNode;
    /** The node at the top of the view (under the pinned headers); -1 for none. */
    onActiveNodeChange: (node: number) => void;
  }
>(function StructureStream(
  {
    model,
    sections,
    context,
    renderLayer,
    renderModule,
    renderNode,
    renderOverlay,
    onActiveNodeChange,
  },
  ref,
) {
  const { rows, fileRows, sectionEnds, layerRows } = model;
  const scrollRef = useRef<HTMLDivElement>(null);

  // Room after the last row, so the last nodes can reach the top too (a chip or `n` scrolls its
  // node there, and the breadcrumb and the rail follow the node at the top).
  const [viewportHeight, setViewportHeight] = useState(0);
  useLayoutEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    setViewportHeight(element.clientHeight);
    const observer = new ResizeObserver(() => setViewportHeight(element.clientHeight));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  const tail = Math.max(0, viewportHeight - PINNED - TAIL_KEPT);

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: useCallback((index: number) => estimate(rows[index]), [rows]),
    getItemKey: useCallback((index: number) => rows[index]?.key ?? index, [rows]),
    overscan: OVERSCAN,
  });

  const items = virtualizer.getVirtualItems();
  const scrollOffset = virtualizer.scrollOffset ?? 0;
  const startOf = (index: number | undefined) =>
    index === undefined || index < 0 ? undefined : virtualizer.measurementsCache[index]?.start;

  // The node at the top, under the pinned headers (a pixel in, so a row scrolled to exactly that
  // edge counts as in view).
  const top = virtualizer.getVirtualItemForOffset(scrollOffset + PINNED + 1);
  const activeNode = top ? nodeAt(model, sections, top.index) : -1;
  useEffect(() => onActiveNodeChange(activeNode), [activeNode, onActiveNodeChange]);

  // Pinned layer: the one whose header is at or above the top; the next one pushes it up.
  const atTop = virtualizer.getVirtualItemForOffset(scrollOffset);
  const pinnedLayer = atTop ? layerAt(model, atTop.index) : -1;
  const nextLayerRow = layerRows.find(
    (row, layer) => layer > pinnedLayer && row > (layerRows[pinnedLayer] ?? -1),
  );
  const nextLayerStart = startOf(nextLayerRow);
  const layerPush =
    nextLayerStart !== undefined
      ? Math.min(0, nextLayerStart - (scrollOffset + LAYER_ROW_HEIGHT))
      : 0;

  // Pinned file: the section just under the layer header, once its own header has gone under.
  const underLayer = virtualizer.getVirtualItemForOffset(scrollOffset + LAYER_ROW_HEIGHT);
  const pinnedSection = underLayer ? sectionAt(model, underLayer.index) : -1;
  const pinnedFileStart = startOf(fileRows[pinnedSection]);
  const fileIsPinned =
    pinnedSection >= 0 &&
    pinnedFileStart !== undefined &&
    pinnedFileStart < scrollOffset + LAYER_ROW_HEIGHT;
  const sectionEnd = startOf(sectionEnds[pinnedSection]) ?? virtualizer.getTotalSize();
  const filePush = Math.min(0, sectionEnd - (scrollOffset + PINNED));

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
          offset = LAYER_ROW_HEIGHT;
        }
        const start = index >= 0 ? virtualizer.measurementsCache[index]?.start : undefined;
        if (start !== undefined && Math.abs(element.scrollTop - (start - offset)) >= 1) {
          element.scrollTop = Math.max(0, start - offset);
        }
      }
    }
    const offsetNow = element.scrollTop;
    let item = virtualizer.getVirtualItemForOffset(offsetNow + PINNED);
    // Removed lines come and go as hunks are applied or peeked at (⌥): anchor on the next row
    // that stays.
    if (item) {
      let index = item.index;
      while (index < rows.length - 1 && isRemovedLine(rows[index])) index++;
      item = virtualizer.measurementsCache[index] ?? item;
    }
    // Anchoring on an expander would hide the lines it reveals above itself.
    if (item && rows[item.index]?.type === "expander" && item.index > 0) {
      let index = item.index - 1;
      while (index > 0 && isRemovedLine(rows[index])) index--;
      item = virtualizer.measurementsCache[index];
    }
    const row = item ? rows[item.index] : undefined;
    anchorRef.current =
      item && row ? { key: row.key, file: row.file, offset: item.start - offsetNow } : null;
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
      scrollToFile: (section) => scrollToOffsetOf(model.fileRows[section], LAYER_ROW_HEIGHT),
      scrollToNode: (node) => {
        const row = model.nodeRows[node];
        // A node shown by its file header: that header goes just below the layer header.
        scrollToOffsetOf(row, model.rows[row]?.type === "file" ? LAYER_ROW_HEIGHT : PINNED);
      },
      scrollToRow: (row) => scrollToOffsetOf(row, PINNED),
      scrollToLayer: (layer) => scrollToOffsetOf(model.layerRows[layer], 0),
      topRow: () => {
        const offset = scrollRef.current?.scrollTop ?? 0;
        return virtualizer.getVirtualItemForOffset(offset + PINNED)?.index ?? 0;
      },
      isRangeVisible: (first, last) => {
        const start = virtualizer.measurementsCache[first]?.start;
        const end = virtualizer.measurementsCache[last]?.end;
        const element = scrollRef.current;
        if (start === undefined || end === undefined || !element) return false;
        const offset = element.scrollTop;
        return end > offset + PINNED && start < offset + element.clientHeight;
      },
    };
  }, [virtualizer, model]);

  const renderRow = (row: StructureRow, pinned: boolean): ReactNode => {
    switch (row.type) {
      case "layer":
        return renderLayer(row.layer, pinned, -1);
      case "module":
        return renderModule(row.layer, row.module);
      case "node":
        return renderNode(row.node);
      case "summary":
      case "layerIntro":
      case "transition":
      case "nodeNotes":
        return renderOverlay?.(row) ?? null;
      default:
        return <RowView row={row} context={context} pinned={pinned} />;
    }
  };

  const pinnedFileRow = fileIsPinned ? rows[fileRows[pinnedSection]] : undefined;
  return (
    <div ref={scrollRef} className="h-full overflow-y-auto overflow-x-hidden" data-diff-stream>
      {/* Pinned headers: a zero-height strip that sticks to the top of the scroll view. */}
      <div className="sticky top-0 z-10 h-0">
        {pinnedFileRow && (
          <div
            className="absolute left-0 top-0 w-full"
            style={{ transform: `translateY(${LAYER_ROW_HEIGHT + filePush}px)` }}
          >
            {renderRow(pinnedFileRow, true)}
          </div>
        )}
        {pinnedLayer >= 0 && (
          <div
            className="absolute left-0 top-0 w-full"
            style={{ transform: `translateY(${layerPush}px)` }}
          >
            {renderLayer(pinnedLayer, true, activeNode)}
          </div>
        )}
      </div>
      <div
        className="relative w-full"
        style={{ height: virtualizer.getTotalSize() + tail }}
      >
        {items.map((item) => {
          const row = rows[item.index];
          if (!row) return null;
          return (
            <div
              key={item.key}
              data-index={item.index}
              ref={virtualizer.measureElement}
              className="absolute left-0 top-0 w-full"
              style={{
                transform: `translateY(${item.start}px)`,
                zIndex: row.type === "file" || row.type === "layer" ? 2 : undefined,
              }}
            >
              {renderRow(row, false)}
            </div>
          );
        })}
      </div>
    </div>
  );
});
