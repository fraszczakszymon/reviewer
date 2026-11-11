/**
 * What the two Changes views share: everything about reading and reviewing a diff, whatever
 * order its files come in. The tree view (`DiffViewer`) shows the view's files in path order; the
 * top-to-bottom view (`../structure/TopToBottomView`) shows **sections** (a file within a layer,
 * with only that layer's hunks) between layer headers and node labels. Both are a list of
 * **items** for this hook, and both render through the same `DiffStream`, so a feature added here
 * works in both:
 *
 * - expanding context, full files, noise files, collapsing (fully applied items collapse);
 * - applied state (the eyes, `v`, ⌥ peek), inherited-source badges, reopened blocks as a diff of
 *   diffs, progress and lines left for the toolbar;
 * - review threads and outdated ones, drafts and the comment box (`c`), open in editor (`o`);
 * - `j`/`k` (hunks) and `v` (apply and move on). `n`/`p` differ (files or nodes): the hosts add
 *   them.
 *
 * Per item, applied state and the rest come from its file in the view (`items.source`); an
 * item's own eye applies only its blocks (`items.blocks`). The stream model is built item by item
 * (reopened blocks, then threads, then drafts) and then handed to the host's `arrange`, which may
 * put rows of its own between the items' rows (and maps the stream model's rows to its own with
 * `fromStream`).
 */
import clsx from "clsx";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from "react";
import {
  core,
  errorMessage,
  type AppliedState,
  type DiffFile,
  type DiffLine,
  type DiffView,
  type RepositoryId,
} from "../../lib/core";
import { useComments, type DraftsSource, type RowComments } from "../drafts/useComments";
import { OutdatedThreads } from "../threads/OutdatedThreads";
import { useThreads, type ThreadsSource } from "../threads/useThreads";
import { Button, IconButton, Kbd } from "../ui";
import { useAppliedCollapse } from "./appliedCollapse";
import type { StreamHandle, StreamLayout } from "./DiffStream";
import { Highlighter, languageOf } from "./highlight";
import { TreeIcon } from "./icons";
import { LinesLeft, blockLineCounts, linesLeft } from "./linesLeft";
import {
  EXPAND_STEP,
  buildModel,
  isFullFile,
  revealed,
  shownFile,
  type FileState,
  type Stop,
  type StreamModel,
} from "./model";
import { useOpenInEditor, type RowEditor } from "./openInEditor";
import { usePreference, FULL_FILES_BY_DEFAULT } from "./preferences";
import { withReopened, type ReopenedRowContext } from "./reopened";
import {
  blockKey,
  fileProgress,
  fileState,
  reviewProgress,
  stateOf,
  type AppliedFlags,
  type Progress,
  type Review,
  type ReviewProgressSummary,
} from "./review";
import { Counts, type ExpandDirection, type RowContext, type RowReview } from "./rows";

/** What the stream shows, item by item. */
export interface StreamItems {
  /** Per item, the file as the stream lays it out (a section holds some of its file's hunks). */
  files: DiffFile[];
  /** Per item, its file in the view; null when the items are the view's files. */
  source: readonly number[] | null;
  /** Per item, the blocks (of its file) its own eye applies; null for all of the file's. */
  blocks: readonly (readonly number[])[] | null;
}

/** The host's layout of the stream model: its rows, maybe with rows of its own between. */
export interface ArrangedModel extends StreamLayout {
  fileRows: number[];
  stops: Stop[];
  /** Per row of the stream model, its row here; absent when they're the same rows. */
  fromStream?: readonly number[];
}

export type Focus = { file: number; hunk: number | null };

export interface ReviewStreamOptions<M extends ArrangedModel> {
  repositoryId: RepositoryId;
  view: DiffView;
  /** The followed PR being reviewed; null when the diff isn't a review. */
  number: number | null;
  /** Its applied state (`useReview`, which the host owns: it may need it before the stream). */
  review: Review | null;
  /** Visible and receiving keyboard shortcuts. */
  active: boolean;
  items: StreamItems;
  /** Lays out the stream model; keep it stable (memoize it) so the layout isn't redone. */
  arrange: (model: StreamModel) => M;
  hunkActions?: RowContext["hunkActions"];
  fileActions?: RowContext["fileActions"];
  drafts?: DraftsSource;
  threads?: ThreadsSource;
  /** A stop (a hunk, or an item shown as one) was focused: a click, `j`/`k`, `v`. */
  onFocusStop?: (file: number, hunk: number | null) => void;
  /** Items the host hides with everything around them (a collapsed layer's sections): they're
   * built as collapsed, so nothing is placed in them, and `arrange` leaves them out. */
  folded?: ReadonlySet<number>;
  /** Shows a folded item again (a draft in it was asked for). */
  unfold?: (item: number) => void;
  /** The PR's progress for the toolbar; null when the diff isn't a review. */
  onProgress: (progress: ReviewProgressSummary | null) => void;
}

export interface ReviewStream<M extends ArrangedModel> {
  model: M;
  streamRef: RefObject<StreamHandle>;
  context: RowContext;
  review: Review | null;
  /** Per file of the view, per block (`review.flags`); null when the diff isn't a review. */
  flags: AppliedFlags | null;
  /** Per item: hunks applied of its total. */
  progress: Progress[] | null;
  /** Per item, as the stream renders it (fully applied ones collapsed). */
  states: Record<number, FileState>;
  focus: Focus | null;
  /** Focuses a stop (and tells `onFocusStop`). */
  focusStop: (file: number, hunk: number | null) => void;
  /** Focuses an item's header without telling `onFocusStop` (n/p, the file tree). */
  setFocus: (focus: Focus | null) => void;
  /** Expands or collapses an item; expanding brings its header to the top. */
  toggleCollapsed: (file: number) => void;
  comments: RowComments | null;
  editor: RowEditor | null;
  /** Rendered over the stream: the open-in-editor toast. */
  overlay: ReactNode;
  /** Rendered above the stream: the applied-state error and outdated threads. */
  banners: ReactNode;
}

/** Per item, the per-block values of its file (`source` maps items to the view's files). */
function perItem<T>(perFile: T[][] | null, source: readonly number[] | null): T[][] | null {
  if (!perFile || !source) return perFile;
  return source.map((file) => perFile[file] ?? []);
}

/** `flags` with `blocks` of one file applied, to look ahead before the state updates. */
function withApplied(flags: AppliedFlags, file: number, blocks: readonly number[]): AppliedFlags {
  const next = [...flags];
  next[file] = [...flags[file]];
  for (const block of blocks) next[file][block] = true;
  return next;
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

/**
 * The stream's handle in the stream model's rows (what the comments hook knows), for a host
 * whose layout has rows of its own: indexes go through `fromStream`.
 */
function streamModelHandle(
  stream: RefObject<StreamHandle>,
  arranged: { readonly current: ArrangedModel | null },
): RefObject<StreamHandle> {
  return {
    get current(): StreamHandle | null {
      const handle = stream.current;
      const map = arranged.current?.fromStream;
      if (!handle || !map) return handle;
      const at = (row: number) => map[row] ?? row;
      return {
        scrollToFile: handle.scrollToFile,
        scrollToRow: (row, align) => handle.scrollToRow(at(row), align),
        topRow: () => Math.max(0, lastAtOrBefore(map, handle.topRow())),
        isRangeVisible: (first, last) => handle.isRangeVisible(at(first), at(last)),
      };
    },
  };
}

export function useReviewStream<M extends ArrangedModel>({
  repositoryId,
  view,
  number,
  review,
  active,
  items,
  arrange,
  hunkActions,
  fileActions,
  drafts,
  threads: threadsSource,
  onFocusStop,
  folded,
  unfold,
  onProgress,
}: ReviewStreamOptions<M>): ReviewStream<M> {
  const [fullByDefault] = usePreference(FULL_FILES_BY_DEFAULT, false);
  const [states, setStates] = useState<Record<number, FileState>>({});
  const [focus, setFocus] = useState<Focus | null>(null);
  /** Where `v` moves to, once the stream shows the hunk it just applied. */
  const [scrollTarget, setScrollTarget] = useState<Focus | null>(null);
  /** An item just expanded: once the stream shows its rows, its header goes to the top. */
  const [revealFile, setRevealFile] = useState<number | null>(null);
  const streamRef = useRef<StreamHandle>(null);
  const highlighter = useMemo(() => new Highlighter(), []);

  const reviewNumber = number ?? undefined;
  const peek = usePeek(active && review !== null);
  const flags = review?.flags ?? null;
  const anyApplied = useMemo(() => !!flags?.some((file) => file.some(Boolean)), [flags]);

  const { source, blocks: itemBlocks } = items;
  const fileOf = useCallback((item: number) => source?.[item] ?? item, [source]);
  const itemFlags = useMemo(() => perItem(flags, source), [flags, source]);
  const inheritedFlags = review?.inherited ?? null;
  const itemInherited = useMemo(() => perItem(inheritedFlags, source), [inheritedFlags, source]);
  const reopened = review?.reopened ?? null;
  const itemReopened = useMemo(() => perItem(reopened, source), [reopened, source]);

  // Latest values for callbacks that must stay stable (rows are memoized on them).
  const latest = useRef({ view, items, states, fullByDefault, review, onFocusStop });
  latest.current = { view, items, states, fullByDefault, review, onFocusStop };
  const inFlight = useRef(new Set<number>());

  const update = useCallback(
    (item: number, change: (state: FileState) => FileState) =>
      setStates((current) => ({ ...current, [item]: change(current[item] ?? {}) })),
    [],
  );

  // Fully applied items render collapsed unless expanded by hand. An item holding part of its
  // file (a section) collapses once *its* blocks are applied.
  const collapseFlags = useMemo(
    () =>
      itemFlags && itemBlocks
        ? itemFlags.map((file, index) => {
            const blocks = itemBlocks[index] ?? [];
            return blocks.length === 0 ? file : blocks.map((block) => !!file[block]);
          })
        : itemFlags,
    [itemFlags, itemBlocks],
  );
  const collapse = useAppliedCollapse(collapseFlags, states, update);
  const shownStates = collapse.states;
  /** What the model is built from: folded items as collapsed (header only, nothing placed). */
  const modelStates = useMemo(() => {
    if (!folded || folded.size === 0) return shownStates;
    const next = { ...shownStates };
    for (const item of folded) next[item] = { ...next[item], collapsed: true };
    return next;
  }, [shownStates, folded]);

  const files = useMemo(
    () => items.files.map((file, index) => shownFile(file, states[index])),
    [items.files, states],
  );

  // Reopened blocks show as a diff of diffs unless switched to their normal diff.
  const [plainDiff, setPlainDiff] = useState<ReadonlySet<string>>(() => new Set());
  const showsDiffOfDiffs = useCallback(
    (item: number, block: number) => {
      const id = view.files[fileOf(item)]?.blocks[block]?.id;
      return !id || !plainDiff.has(blockKey(id));
    },
    [view, plainDiff, fileOf],
  );

  const baseModel = useMemo(
    () =>
      withReopened(
        buildModel(
          items.files,
          modelStates,
          fullByDefault,
          itemFlags ? { flags: itemFlags, peek: peek && anyApplied } : null,
        ),
        itemReopened,
        showsDiffOfDiffs,
      ),
    [
      items.files,
      modelStates,
      fullByDefault,
      itemFlags,
      peek,
      anyApplied,
      itemReopened,
      showsDiffOfDiffs,
    ],
  );
  // Review threads (ticket 14) go in as rows of their own, after reopened blocks; drafts and the
  // comment box (ticket 12) after them, below the threads of their line.
  const {
    model: threadModel,
    threads,
    outdated: outdatedThreads,
  } = useThreads({
    source: number !== null ? threadsSource : undefined,
    view,
    files,
    states: modelStates,
    baseModel,
  });
  const arrangedRef = useRef<M | null>(null);
  const commentStream = useMemo(() => streamModelHandle(streamRef, arrangedRef), []);
  // Comments show only in expanded items: opening a box on (or jumping to a draft in) a folded
  // or collapsed item shows it first.
  const shownStatesRef = useRef(shownStates);
  shownStatesRef.current = shownStates;
  const latestUnfold = useRef(unfold);
  latestUnfold.current = unfold;
  const { toggleCollapsed: toggle } = collapse;
  const expandItem = useCallback(
    (item: number) => {
      latestUnfold.current?.(item);
      if (shownStatesRef.current[item]?.collapsed) toggle(item);
    },
    [toggle],
  );
  const { model: streamModel, comments } = useComments({
    repositoryId,
    number: reviewNumber ?? null,
    view,
    files,
    states: modelStates,
    baseModel: threadModel,
    active,
    source: drafts,
    focus,
    streamRef: commentStream,
    onExpandFile: expandItem,
  });
  const model = useMemo(() => arrange(streamModel), [arrange, streamModel]);
  arrangedRef.current = model;

  // "Open in <editor>" (ticket 13): the file headers' button, `o`, and a toast saying where.
  const openInEditor = useOpenInEditor({
    repositoryId,
    number: reviewNumber ?? null,
    files,
    rows: streamModel.rows,
    focus,
    selection: comments?.selection ?? null,
    active,
  });
  const editor = openInEditor.editor;
  const languages = useMemo(() => items.files.map((file) => languageOf(file.path)), [items.files]);
  const fullFile = useMemo(
    () => files.map((file, index) => isFullFile(file, states[index], fullByDefault)),
    [files, states, fullByDefault],
  );

  /** Run one read for an item, flagging it busy and recording a failure on it. */
  const read = useCallback(
    async <T,>(
      item: number,
      run: () => Promise<T>,
      apply: (state: FileState, value: T) => FileState,
    ) => {
      if (inFlight.current.has(item)) return;
      inFlight.current.add(item);
      update(item, (state) => ({ ...state, busy: true, error: undefined }));
      try {
        const value = await run();
        update(item, (state) => ({ ...apply(state, value), busy: false }));
      } catch (error) {
        update(item, (state) => ({ ...state, busy: false, error: errorMessage(error) }));
      } finally {
        inFlight.current.delete(item);
      }
    },
    [update],
  );

  const withLines = (state: FileState, lines: DiffLine[]): Map<number, DiffLine> => {
    const context = new Map(state.context);
    for (const line of lines) if (line.newLine !== null) context.set(line.newLine, line);
    return context;
  };

  // Context and full files: only items laid out as their whole file list gaps (sections whose
  // hunks read in another order have none).
  const onNeedFullFile = useCallback(
    (item: number) => {
      const { view, items, states } = latest.current;
      const state = states[item];
      const file = shownFile(items.files[item], state);
      if (state?.fullLoaded || state?.error || !file.newPath || file.gaps.length === 0) return;
      const request = { commit: view.commits.head, path: file.newPath, gaps: file.gaps };
      void read(
        item,
        () => core.diffFullFile(repositoryId, request),
        (state, gaps) => ({ ...state, context: withLines(state, gaps.flat()), fullLoaded: true }),
      );
    },
    [read, repositoryId],
  );

  const onExpand = useCallback(
    (item: number, gapIndex: number, direction: ExpandDirection) => {
      const { view, items, states } = latest.current;
      const state = states[item];
      const file = shownFile(items.files[item], state);
      const gap = file.gaps[gapIndex];
      if (!gap || !file.newPath) return;
      const { top, bottom } = revealed(state, gapIndex, gap.lines);
      const hidden = gap.lines - top - bottom;
      const count = direction === "all" ? hidden : Math.min(EXPAND_STEP, hidden);
      if (count <= 0) return;
      // "Down" grows the top of the gap (below the previous hunk), "up" its bottom.
      const start =
        direction === "up" ? gap.newStart + gap.lines - bottom - count : gap.newStart + top;
      const reveal = (current: FileState): FileState => {
        const now = revealed(current, gapIndex, gap.lines);
        const next =
          direction === "up"
            ? { top: now.top, bottom: now.bottom + count }
            : { top: now.top + count, bottom: now.bottom };
        return { ...current, reveal: { ...current.reveal, [gapIndex]: next } };
      };
      let missing = false;
      for (let n = start; n < start + count; n++) if (!state?.context?.has(n)) missing = true;
      if (!missing) {
        update(item, reveal);
        return;
      }
      const request = {
        commit: view.commits.head,
        path: file.newPath,
        oldStart: gap.oldStart + (start - gap.newStart),
        newStart: start,
        count,
      };
      void read(
        item,
        () => core.diffContext(repositoryId, request),
        (state, lines) => reveal({ ...state, context: withLines(state, lines) }),
      );
    },
    [read, update, repositoryId],
  );

  const onShowNoise = useCallback(
    (item: number, show: boolean) => {
      const { view, states } = latest.current;
      if (show) setRevealFile(item);
      if (!show || states[item]?.loaded) {
        update(item, (state) => ({ ...state, showNoise: show }));
        return;
      }
      const path = view.files[fileOf(item)].path;
      void read(
        item,
        () => core.diffFile(repositoryId, view.commits, path, view.options),
        (state, loaded: DiffFile) => ({ ...state, loaded, showNoise: true }),
      ).then(() => setRevealFile(item));
    },
    [read, update, repositoryId, fileOf],
  );

  // Expanding a collapsed item (fully applied, or collapsed by hand) lands on its header.
  const toggleCollapsed = useCallback(
    (item: number) => {
      if (shownStatesRef.current[item]?.collapsed) setRevealFile(item);
      toggle(item);
    },
    [toggle],
  );

  const onToggleFullFile = useCallback(
    (item: number) => {
      const { items, fullByDefault } = latest.current;
      update(item, (state) => ({
        ...state,
        fullFile: !isFullFile(shownFile(items.files[item], state), state, fullByDefault),
        error: undefined,
      }));
    },
    [update],
  );

  const focusStop = useCallback((file: number, hunk: number | null) => {
    setFocus({ file, hunk });
    latest.current.onFocusStop?.(file, hunk);
  }, []);

  /** The blocks of a display hunk of an item (as shown), or (with `hunk` null) the item's own. */
  const blocksOf = useCallback(
    (item: number, hunk: number | null): readonly number[] => {
      const { view, items, states } = latest.current;
      if (hunk === null) {
        return items.blocks?.[item] ?? view.files[fileOf(item)].blocks.map((_, index) => index);
      }
      return shownFile(items.files[item], states[item]).hunks[hunk]?.blocks ?? [];
    },
    [fileOf],
  );

  /** Clicking an eye: applies the hunk or item unless it's fully applied, then un-applies it. */
  const onToggleApplied = useCallback(
    (item: number, hunk: number | null) => {
      const review = latest.current.review;
      if (!review) return;
      const file = fileOf(item);
      const blocks = blocksOf(item, hunk);
      review.setApplied(file, blocks, stateOf(review.flags[file], blocks) !== "applied");
    },
    [blocksOf, fileOf],
  );

  const fileStates = useMemo(
    () =>
      itemFlags?.map((file, index): AppliedState => {
        const blocks = itemBlocks?.[index];
        return blocks ? stateOf(file, blocks) : fileState(file);
      }) ?? null,
    [itemFlags, itemBlocks],
  );
  const progress = useMemo(
    () =>
      itemFlags ? items.files.map((file, index) => fileProgress(file, itemFlags[index])) : null,
    [items.files, itemFlags],
  );
  const rowReview: RowReview | null = useMemo(
    () =>
      itemFlags && fileStates && progress
        ? {
            flags: itemFlags,
            fileStates,
            progress,
            onToggle: onToggleApplied,
            inherited: itemInherited ?? undefined,
            number: reviewNumber,
          }
        : null,
    [itemFlags, fileStates, progress, onToggleApplied, itemInherited, reviewNumber],
  );

  const reopenedContext: ReopenedRowContext | undefined = useMemo(
    () =>
      itemReopened && reviewNumber !== undefined
        ? {
            blocks: itemReopened,
            number: reviewNumber,
            showsDiffOfDiffs,
            onToggleMode: (item, block) => {
              const { view } = latest.current;
              const id = view.files[fileOf(item)]?.blocks[block]?.id;
              if (!id) return;
              setPlainDiff((current) => {
                const next = new Set(current);
                if (next.has(blockKey(id))) next.delete(blockKey(id));
                else next.add(blockKey(id));
                return next;
              });
            },
            onApply: (item, block) =>
              latest.current.review?.setApplied(fileOf(item), [block], true),
          }
        : undefined,
    [itemReopened, reviewNumber, showsDiffOfDiffs, fileOf],
  );

  // The PR's progress and the lines left, for the toolbar: the whole PR, in either view.
  const lineCounts = useMemo(() => blockLineCounts(view.files), [view]);
  const reopenedCount = useMemo(
    () => reopened?.reduce((sum, file) => sum + file.filter(Boolean).length, 0) ?? 0,
    [reopened],
  );
  useLayoutEffect(() => {
    onProgress(
      flags
        ? {
            ...reviewProgress(view.files, flags),
            left: linesLeft(lineCounts, flags),
            reopened: reopenedCount,
          }
        : null,
    );
  }, [view, flags, lineCounts, reopenedCount, onProgress]);

  const context: RowContext = useMemo(
    () => ({
      files,
      states: shownStates,
      fullFile,
      languages,
      highlighter,
      focus,
      onToggleCollapsed: toggleCollapsed,
      onToggleFullFile,
      onExpand,
      onNeedFullFile,
      onShowNoise,
      onFocus: focusStop,
      review: rowReview,
      hunkActions,
      fileActions,
      comments,
      reopened: reopenedContext,
      editor,
      threads,
    }),
    [
      files,
      shownStates,
      fullFile,
      languages,
      highlighter,
      focus,
      toggleCollapsed,
      onToggleFullFile,
      onExpand,
      onNeedFullFile,
      onShowNoise,
      focusStop,
      rowReview,
      hunkActions,
      fileActions,
      comments,
      reopenedContext,
      editor,
      threads,
    ],
  );

  // `v` applied a hunk and picked the next one: scroll there once the stream shows the change.
  useEffect(() => {
    if (!scrollTarget) return;
    const stream = streamRef.current;
    const stop = model.stops.find(
      (stop) => stop.file === scrollTarget.file && stop.hunk === scrollTarget.hunk,
    );
    if (stream && stop) {
      if (stop.hunk === null) stream.scrollToFile(stop.file);
      else stream.scrollToRow(stop.row);
    }
    setScrollTarget(null);
  }, [model, scrollTarget]);

  // An item was expanded: put its header at the top, on the rebuilt rows (`scrollToFile` settles
  // again once the rows around it are measured).
  useEffect(() => {
    if (revealFile === null) return;
    if (model.fileRows[revealFile] !== undefined) streamRef.current?.scrollToFile(revealFile);
    setRevealFile(null);
  }, [model, revealFile]);

  // j/k: hunks (and items shown as a single item); v: apply and move on. In stream order.
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.metaKey || event.ctrlKey || event.altKey || isEditable(event.target)) return;
      const stream = streamRef.current;
      const keys = flags ? ["j", "k", "v"] : ["j", "k"];
      if (!stream || !keys.includes(event.key)) return;
      event.preventDefault();
      const { stops, fileRows, fileEnds, rows } = model;
      const fileEnd = (file: number) => fileEnds?.[file] ?? fileRows[file + 1] ?? rows.length;
      const index = focus
        ? stops.findIndex((stop) => stop.file === focus.file && stop.hunk === focus.hunk)
        : -1;
      const current = stops[index] as Stop | undefined;
      // Keys move on from the focus while any of it is in view, otherwise from what's in view.
      const visible =
        current !== undefined &&
        stream.isRangeVisible(
          current.row,
          Math.min(stops[index + 1]?.row ?? rows.length, fileEnd(current.file)) - 1,
        );

      if (event.key === "j" || event.key === "k") {
        let target: Stop | undefined;
        if (current && visible) {
          target = stops[event.key === "j" ? index + 1 : index - 1];
        } else {
          const top = stream.topRow();
          target =
            event.key === "j"
              ? stops.find((stop) => stop.row >= top)
              : [...stops].reverse().find((stop) => stop.row < top);
        }
        if (!target) return;
        focusStop(target.file, target.hunk);
        if (target.hunk === null) stream.scrollToFile(target.file);
        else stream.scrollToRow(target.row);
        return;
      }
      if (!flags) return;
      // v: the current hunk is the focus while it's in view, else the one at the top of the
      // view (or the next one, between items).
      let at = current && visible ? index : -1;
      if (at < 0) {
        const top = stream.topRow();
        const above = stops.findLastIndex((stop) => stop.row <= top);
        at =
          above >= 0 && top < fileEnd(stops[above].file)
            ? above
            : stops.findIndex((stop) => stop.row >= top);
      }
      const target = stops[at];
      if (!target) return;
      // A hunk without blocks (whitespace hidden, its lines aligned differently than in the
      // normal diff) has nothing to apply: never stop on it.
      const stateIn = (flags: AppliedFlags, stop: Stop): AppliedState => {
        const blocks = blocksOf(stop.file, stop.hunk);
        return blocks.length === 0 ? "applied" : stateOf(flags[fileOf(stop.file)], blocks);
      };
      const blocks = blocksOf(target.file, target.hunk);
      if (stateIn(flags, target) !== "applied") onToggleApplied(target.file, target.hunk);
      // The next unapplied hunk after it, wrapping around; judged with the hunk applied.
      const after = withApplied(flags, fileOf(target.file), blocks);
      let next: Stop | undefined;
      for (let step = 1; step < stops.length && !next; step++) {
        const stop = stops[(at + step) % stops.length];
        if (stateIn(after, stop) !== "applied") next = stop;
      }
      const goal = next ?? target;
      focusStop(goal.file, goal.hunk);
      if (next) setScrollTarget({ file: next.file, hunk: next.hunk });
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, model, focus, flags, blocksOf, fileOf, onToggleApplied, focusStop]);

  const banners = (
    <>
      {review?.error && (
        <div className="flex shrink-0 items-center gap-2 border-b border-separator bg-danger/10 px-4 py-1.5 text-sm text-danger">
          <span className="selectable min-w-0 flex-1">
            Couldn't update the applied state, so it was reloaded: {review.error}
          </span>
          <Button onClick={review.dismissError}>Dismiss</Button>
        </div>
      )}
      <OutdatedThreads
        threads={outdatedThreads}
        head={view.commits.head}
        onReply={threadsSource?.onReply}
      />
    </>
  );

  return {
    model,
    streamRef,
    context,
    review,
    flags,
    progress,
    states: shownStates,
    focus,
    focusStop,
    setFocus,
    toggleCollapsed,
    comments,
    editor,
    overlay: openInEditor.toast,
    banners,
  };
}

/**
 * The Changes toolbar both views share: the PR's progress and lines left on the left, then the
 * host's controls (`children`); on the right the host's extras, the diff's counts, "Hide
 * whitespace" and the sidebar toggle.
 */
export function ViewerToolbar({
  view,
  progress,
  children,
  end,
  sidebar,
}: {
  view: DiffView | null;
  progress: ReviewProgressSummary | null;
  children?: ReactNode;
  /** Right-side extras, before the counts. */
  end?: ReactNode;
  sidebar: { open: boolean; label: string; onToggle: () => void };
}) {
  const [hideWhitespace, setHideWhitespace] = usePreference(HIDE_WHITESPACE, false);
  return (
    <div className="no-scrollbar flex h-9 min-w-0 shrink-0 items-center gap-3 overflow-x-auto border-b border-separator px-4">
      {view && progress && <ReviewMeter progress={progress} />}
      {view && progress?.left && <LinesLeft left={progress.left} />}
      {view && !!progress?.reopened && (
        <span
          className="shrink-0 select-none text-xs text-warning"
          title="Changes you applied before moving to this revision that changed since"
        >
          {progress.reopened} reopened
        </span>
      )}
      {children}
      <div className="ml-auto flex shrink-0 items-center gap-3">
        {end}
        {view && (
          <>
            <span className="text-xs text-muted">
              {view.files.length} {view.files.length === 1 ? "file" : "files"}
            </span>
            <Counts additions={view.additions} deletions={view.deletions} />
          </>
        )}
        <label
          className="flex items-center gap-1.5 text-xs text-muted"
          title={
            "Like GitHub's ?w=1: changes that only touch whitespace are hidden, in every PR.\n" +
            "Applying a hunk still applies its whole change block."
          }
        >
          <input
            type="checkbox"
            className="accent-[rgb(var(--accent))]"
            checked={hideWhitespace}
            onChange={(event) => setHideWhitespace(event.target.checked)}
          />
          Hide whitespace
        </label>
        <IconButton
          label={sidebar.label}
          onClick={sidebar.onToggle}
          className={clsx(sidebar.open && "text-fg")}
        >
          <TreeIcon />
        </IconButton>
      </div>
    </div>
  );
}

/** The sidebar's footer: the keys that work in the stream. */
export function KeyHints({
  second,
  stream,
}: {
  /** What `n`/`p` move between. */
  second: "files" | "nodes";
  stream: Pick<ReviewStream<ArrangedModel>, "flags" | "comments" | "editor">;
}) {
  return (
    <p className="flex flex-wrap items-center gap-1 border-t border-separator px-3 py-2 text-xs text-subtle">
      <Kbd>j</Kbd>
      <Kbd>k</Kbd> hunks <span className="mx-1" /> <Kbd>n</Kbd>
      <Kbd>p</Kbd> {second}
      {stream.flags && (
        <>
          <span className="mx-1" /> <Kbd>v</Kbd> apply <span className="mx-1" />
          <Kbd>⌥</Kbd> peek
        </>
      )}
      {stream.comments && (
        <>
          <span className="mx-1" /> <Kbd>c</Kbd> comment
        </>
      )}
      {stream.editor && (
        <>
          <span className="mx-1" /> <Kbd>o</Kbd> open in {stream.editor.name ?? "editor"}
        </>
      )}
    </p>
  );
}

/**
 * "Hide whitespace" (GitHub's `?w=1`): one global preference, remembered on this Mac. Every
 * mounted viewer follows it, so flipping it in one PR tab reloads the others too.
 */
export const HIDE_WHITESPACE = "viewer.hideWhitespace";

/** The PR's progress in the toolbar: a slim bar and "12/40 hunks". */
export function ReviewMeter({ progress }: { progress: ReviewProgressSummary }) {
  const { hunks, files } = progress;
  const done = hunks.total > 0 && hunks.applied === hunks.total;
  return (
    <span
      className="flex shrink-0 select-none items-center gap-1.5 text-xs tabular-nums text-muted"
      title={`${hunks.applied} of ${hunks.total} hunks applied · ${files.applied} of ${files.total} files`}
    >
      <span className="h-1 w-14 overflow-hidden rounded-full bg-fg/10">
        <span
          className={clsx(
            "block h-full rounded-full transition-[width] duration-200",
            done ? "bg-success" : "bg-accent/70",
          )}
          style={{ width: `${hunks.total ? (hunks.applied / hunks.total) * 100 : 0}%` }}
        />
      </span>
      <span className={clsx(done && "text-success")}>
        {hunks.applied}/{hunks.total} hunks
      </span>
      {files.total > 0 && (
        <span
          className={clsx(files.applied === files.total ? "text-success" : "text-muted")}
          title={`${files.total - files.applied} of ${files.total} files still have changes you haven't applied`}
        >
          ·{" "}
          {files.applied === files.total
            ? "all files"
            : `${files.total - files.applied} ${files.total - files.applied === 1 ? "file" : "files"} left`}
        </span>
      )}
    </span>
  );
}

/**
 * Whether ⌥ is held while the viewer is active: applied blocks then show as diffs. Released
 * keys can go unseen (the window lost focus mid-press), so blur and any pointer move without ⌥
 * end the peek too.
 */
export function usePeek(enabled: boolean): boolean {
  const [peek, setPeek] = useState(false);
  const current = useRef(false);
  useEffect(() => {
    const set = (value: boolean) => {
      if (current.current === value) return;
      current.current = value;
      setPeek(value);
    };
    if (!enabled) {
      set(false);
      return;
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Alt") set(true);
    };
    const onKeyUp = (event: KeyboardEvent) => {
      if (event.key === "Alt" || !event.altKey) set(false);
    };
    const onPointer = (event: MouseEvent) => {
      if (!event.altKey) set(false);
    };
    const off = () => set(false);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("mousemove", onPointer);
    window.addEventListener("blur", off);
    document.addEventListener("visibilitychange", off);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("mousemove", onPointer);
      window.removeEventListener("blur", off);
      document.removeEventListener("visibilitychange", off);
      off();
    };
  }, [enabled]);
  return peek;
}

export function isEditable(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
  );
}
