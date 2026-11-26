/**
 * What the two Changes views share: everything about reading and reviewing a diff, whatever
 * order its files come in. The tree view (`DiffViewer`) shows the view's files in path order; the
 * Layers view (`../structure/LayersView`) shows **sections** (a file within a layer,
 * with only that layer's hunks) between layer headers and node labels. Both are a list of
 * **items** for this hook, and both render through the same `DiffStream`, so a feature added here
 * works in both:
 *
 * - expanding context, full files, noise files, collapsing (fully applied items collapse);
 * - applied state (the eyes, `v`, ⌥ peek), inherited-source badges, reopened blocks as what
 *   changed since you viewed them (`since.ts`), progress and lines left for the toolbar;
 * - review threads and outdated ones, drafts and the comment box (`c`), open in editor (`o`);
 * - `j`/`k` (hunks), `v` (apply and move on) and `f` (the current hunk's file in full, or back).
 *   `j`/`k` walk the visits first (`visits.ts`: back to where `v` or a jump came from, and
 *   forward again), then move on in the order. `n`/`p` differ (files or nodes): the hosts add
 *   them (`walkVisits` serves the tree view's);
 * - one hunk at a time (a global preference): the stream shows only the current stop, and the
 *   stop shown is the focus (`streamProps`, which the hosts pass to `DiffStream`);
 * - the right-click menu (`onContextMenu`, on the stream's container): copy a link or permalink
 *   to the line, the selected lines or the file, or the file's path (`codeLinks.ts`);
 * - ⌘F (`find.ts`, `FindBar.tsx`; the bar is in `banners`): one hunk at a time, the slice shown;
 *   otherwise the whole PR, the stream showing only the files with a match (`finding`), expanded
 *   and in full, and `arrange` told which items those are.
 *
 * Per item, applied state and the rest come from its file in the view (`items.source`); an
 * item's own eye applies only its blocks (`items.blocks`). The stream model is built item by item
 * (reopened blocks, then threads, then drafts) and then handed to the host's `arrange`, which may
 * put rows of its own between the items' rows (and maps the stream model's rows to its own with
 * `fromStream`).
 */
import { createPortal } from "react-dom";
import {
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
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
import { FoldIcon, UnfoldIcon } from "@primer/octicons-react";
import { Button, Kbd } from "../ui";
import { Toast, type Notice } from "../Notices";
import { copyText } from "../pr/CopyChip";
import { PrTabBarSlot } from "../pr/tabBarSlot";
import { useAppliedCollapse } from "./appliedCollapse";
import {
  permalink,
  popUpMenu,
  prFilesLink,
  type CodeLinks,
  type LineSpan,
  type MenuEntry,
} from "./codeLinks";
import type { ShownSlice, SingleProps, StreamHandle, StreamLayout } from "./DiffStream";
import { composeRows, keepItems } from "./find";
import { FindBar, useFindAcross, useFindMatches, useFindState } from "./FindBar";
import { Highlighter, languageOf } from "./highlight";
import { SidebarIcon } from "./icons";
import { blockLineCounts, linesLeft } from "./linesLeft";
import {
  EXPAND_STEP,
  buildModel,
  findHunk,
  isFullFile,
  revealed,
  shownFile,
  type FileState,
  type Row,
  type Stop,
  type StreamModel,
} from "./model";
import { useOpenInEditor, type RowEditor } from "./openInEditor";
import { usePreference, FULL_FILES_BY_DEFAULT, ONE_HUNK_AT_A_TIME } from "./preferences";
import type { RowReopened } from "./reopened";
import { withReopenedLabels, withSince } from "./since";
import { NO_VISITS, replaceVisit, sameFocus, visit, walk, type Visits } from "./visits";
import {
  fileProgress,
  isSingleItem,
  fileState,
  reviewProgress,
  stateOf,
  type AppliedFlags,
  type Progress,
  type Review,
  type ReviewProgressSummary,
} from "./review";
import {
  Counts,
  type ExpandDirection,
  type RowContext,
  type RowFind,
  type RowReview,
} from "./rows";
import {
  HIDE_WHITESPACE,
  OneHunkToggle,
  ReviewMeter,
  ToolbarIconButton,
  ViewOptions,
} from "./toolbarControls";

export { HIDE_WHITESPACE };

/** What the stream shows, item by item. */
export interface StreamItems {
  /** Per item, the file as the stream lays it out (a section holds some of its file's hunks). */
  files: DiffFile[];
  /** Per item, its file in the view; null when the items are the view's files. */
  source: readonly number[] | null;
  /** Per item, the blocks (of its file) its own eye applies; null for all of the file's. */
  blocks: readonly (readonly number[])[] | null;
  /**
   * Per item, the file it lays out instead while shown in full, when its own can't be (a Guided
   * card holding part of its file, or reading its hunks out of order, has no gaps); null when it
   * can. Its hunks are numbered in that file then (`findHunk` maps them).
   */
  whole?: readonly (DiffFile | null)[];
}

/** The host's layout of the stream model: its rows, maybe with rows of its own between. */
export interface ArrangedModel extends StreamLayout {
  fileRows: number[];
  stops: Stop[];
  /** Per row of the stream model, its row here; absent when they're the same rows. */
  fromStream?: readonly number[];
}

export type Focus = { file: number; hunk: number | null };

/** A place in the PR's code to show (story 224, ⌘O's Jump to change): a file at the head, and a
 * line of it (null: its first change). */
export interface LineReveal {
  path: string;
  line: number | null;
}

/** A host's ask to show a `LineReveal`, and what to tell once it's shown. */
export interface RevealRequest {
  at: LineReveal;
  onRevealed: () => void;
}

/** The toolbar's "expand / collapse viewed files" (not one hunk at a time: nothing collapses). */
export interface ViewedFold {
  /** Fully applied ("viewed") files (and, in the Guided view, sections). */
  count: number;
  /** Every one of them is expanded. */
  expanded: boolean;
  toggle: () => void;
}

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
  /**
   * Lays out the stream model (built from `files`, per item the file laid out); keep it stable
   * (memoize it) so the layout isn't redone. While ⌘F finds across the PR, `only` lists the items
   * shown: the others have no rows in `model` (an empty span), and nothing of the host's should
   * stay collapsed around the shown ones (a Guided section); null otherwise.
   */
  arrange: (model: StreamModel, files: readonly DiffFile[], only: ReadonlySet<number> | null) => M;
  hunkActions?: RowContext["hunkActions"];
  fileActions?: RowContext["fileActions"];
  drafts?: DraftsSource;
  threads?: ThreadsSource;
  /** A stop (a hunk, or an item shown as one) was focused: a click, `j`/`k`, `v`. */
  onFocusStop?: (file: number, hunk: number | null) => void;
  /** Items the host hides with everything around them (a collapsed section's cards): they're
   * built as collapsed, so nothing is placed in them, and `arrange` leaves them out. */
  folded?: ReadonlySet<number>;
  /** Shows a folded item again (a draft in it was asked for). */
  unfold?: (item: number) => void;
  /** The PR's progress for the toolbar; null when the diff isn't a review. */
  onProgress: (progress: ReviewProgressSummary | null) => void;
  /** Where the code is on GitHub, for the right-click menu's links. */
  links?: CodeLinks | null;
  /** A place to show once the stream is on screen (⌘O's Jump to change); `onLineRevealed` is
   * told when it's done. */
  revealLine?: LineReveal | null;
  onLineRevealed?: () => void;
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
  /**
   * Goes to the visit `step` away from the current one (`visits.ts`), the nearest in another item
   * with `newItem` (an item collapsed since opens). False when there is none, or when the focus
   * isn't in view (keys then move on from what is).
   */
  walkVisits: (step: 1 | -1, newItem?: boolean) => boolean;
  comments: RowComments | null;
  editor: RowEditor | null;
  /** Rendered over the stream: the open-in-editor toast. */
  overlay: ReactNode;
  /** Rendered above the stream: the applied-state error and outdated threads. */
  banners: ReactNode;
  /** For `DiffStream`: one hunk at a time. */
  streamProps: Required<SingleProps>;
  /** On the stream's container: the right-click menu (copy links, the path). */
  onContextMenu: (event: ReactMouseEvent<HTMLElement>) => void;
  /** Viewed files: how many, whether all are expanded, and expanding or collapsing them all;
   * null one hunk at a time and while finding across the PR. */
  viewed: { count: number; expanded: boolean; setExpanded: (expanded: boolean) => void } | null;
  /** ⌘F across the PR: the items shown (the files with a match), nothing the host collapses
   * applying meanwhile; null otherwise. */
  finding: ReadonlySet<number> | null;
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
        scrollToRow: (row, align, offset) => handle.scrollToRow(at(row), align, offset),
        rowOffset: (row) => handle.rowOffset(at(row)),
        topRow: () => Math.max(0, lastAtOrBefore(map, handle.topRow())),
        isRangeVisible: (first, last) => handle.isRangeVisible(at(first), at(last)),
        revealElement: handle.revealElement,
        revealRow: (row, offset) => handle.revealRow(at(row), offset),
        viewHeight: handle.viewHeight,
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
  links = null,
  revealLine = null,
  onLineRevealed,
}: ReviewStreamOptions<M>): ReviewStream<M> {
  const [fullByDefault] = usePreference(FULL_FILES_BY_DEFAULT, false);
  const [oneHunk] = usePreference(ONE_HUNK_AT_A_TIME, false);
  const [states, setStates] = useState<Record<number, FileState>>({});
  const [focus, setFocus] = useState<Focus | null>(null);
  /** Where the reviewer went (`visits.ts`). */
  const visits = useRef<Visits>(NO_VISITS);
  /** The next focus is the current visit laid out anew (`f`), not a new visit. */
  const relaidOut = useRef(false);
  /** Where `v` moves to once the stream shows the hunk it just applied, or the hunk `f` stays on
   * (`offset`: where it was, below the pinned headers). */
  const [scrollTarget, setScrollTarget] = useState<(Focus & { offset?: number }) | null>(null);
  /** An item just expanded: once the stream shows its rows, its header goes to the top. */
  const [revealFile, setRevealFile] = useState<number | null>(null);
  const streamRef = useRef<StreamHandle>(null);
  const revealElement = useCallback(
    (element: HTMLElement) => streamRef.current?.revealElement(element),
    [],
  );
  const highlighter = useMemo(() => new Highlighter(), []);

  const reviewNumber = number ?? undefined;
  const peek = usePeek(active && review !== null);
  const flags = review?.flags ?? null;
  const anyApplied = useMemo(() => !!flags?.some((file) => file.some(Boolean)), [flags]);

  const { source, blocks: itemBlocks } = items;
  const fileOf = useCallback((item: number) => source?.[item] ?? item, [source]);

  // ⌘F. Across the PR (every hunk in one scroll), the stream shows only the items `findShown`
  // lists, expanded (unless collapsed while finding) and in full; the others are built collapsed
  // and then left out. Closing the bar drops all of it: nothing here touches `states`.
  const find = useFindState(active);
  const across = useFindAcross({
    repositoryId,
    view,
    itemCount: items.files.length,
    source,
    enabled: find.open && !oneHunk,
    query: find.query,
  });
  const findShown = oneHunk ? null : across.shown;
  /** Items collapsed by hand while finding (their chevron), until the results change. */
  const [findCollapsed, setFindCollapsed] = useState<{
    shown: ReadonlySet<number> | null;
    items: ReadonlySet<number>;
  }>({ shown: null, items: new Set() });
  const collapsedWhileFinding =
    findCollapsed.shown === findShown ? findCollapsed.items : EMPTY_ITEMS;
  const latestFind = useRef({ shown: findShown, collapsed: collapsedWhileFinding });
  latestFind.current = { shown: findShown, collapsed: collapsedWhileFinding };
  const itemFlags = useMemo(() => perItem(flags, source), [flags, source]);
  const inheritedFlags = review?.inherited ?? null;
  const itemInherited = useMemo(() => perItem(inheritedFlags, source), [inheritedFlags, source]);
  const reopened = review?.reopened ?? null;
  const itemReopened = useMemo(() => perItem(reopened, source), [reopened, source]);

  // An item shown in full that can't be (`items.whole`) lays out its whole file instead.
  const laidOut = useMemo(
    () =>
      items.files.map((file, index) => {
        const whole = items.whole?.[index];
        const full = !!findShown?.has(index) || (states[index]?.fullFile ?? fullByDefault);
        return whole && full ? whole : file;
      }),
    [items, states, fullByDefault, findShown],
  );

  // Latest values for callbacks that must stay stable (rows are memoized on them).
  const latest = useRef({ view, items, laidOut, states, fullByDefault, review, onFocusStop, focus });
  latest.current = { view, items, laidOut, states, fullByDefault, review, onFocusStop, focus };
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
  // One hunk at a time keeps viewed items open, so `j`/`k` step through every hunk.
  const collapse = useAppliedCollapse(collapseFlags, states, update, !oneHunk);
  // Finding across the PR: the items shown are expanded, viewed or not (unless collapsed while
  // finding), and in full, so every match is a row; the others are collapsed (and left out of
  // the layout below).
  const shownStates = useMemo(() => {
    if (!findShown) return collapse.states;
    const next: Record<number, FileState> = {};
    for (let item = 0; item < items.files.length; item++) {
      const state = collapse.states[item];
      next[item] = findShown.has(item)
        ? { ...state, collapsed: collapsedWhileFinding.has(item), fullFile: true }
        : { ...state, collapsed: true };
    }
    return next;
  }, [collapse.states, findShown, collapsedWhileFinding, items.files.length]);
  /** What the model is built from: folded items as collapsed (header only, nothing placed). */
  const modelStates = useMemo(() => {
    if (findShown || !folded || folded.size === 0) return shownStates;
    const next = { ...shownStates };
    for (const item of folded) next[item] = { ...next[item], collapsed: true };
    return next;
  }, [shownStates, folded, findShown]);

  // An item holding part of its file (a Guided card) shows only its own blocks as changes.
  const ownBlocks = useMemo(
    () =>
      itemBlocks?.map((blocks) => (blocks.length > 0 ? new Set(blocks) : null)) ?? null,
    [itemBlocks],
  );
  // Reopened blocks read as what changed since you viewed them, unless ⌥ peeks at the PR's own
  // diff (`since.ts`). What the model and the rows are built from.
  const shownLayout = useMemo(
    () => (peek ? laidOut : withSince(laidOut, itemReopened, ownBlocks)),
    [peek, laidOut, itemReopened, ownBlocks],
  );
  const files = useMemo(
    () => shownLayout.map((file, index) => shownFile(file, states[index])),
    [shownLayout, states],
  );

  const baseModel = useMemo(
    () =>
      withReopenedLabels(
        buildModel(
          shownLayout,
          modelStates,
          fullByDefault,
          // ⌥ only changes something when blocks are applied or another card's show.
          { flags: itemFlags ?? [], peek: peek && (anyApplied || ownBlocks !== null) },
          ownBlocks,
        ),
        itemReopened,
        ownBlocks,
      ),
    [shownLayout, modelStates, fullByDefault, itemFlags, peek, anyApplied, ownBlocks, itemReopened],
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
    reveal: revealElement,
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
  /** Collapses (or expands) an item the find view shows, until the results change. */
  const collapseWhileFinding = useCallback((item: number, collapsed: boolean) => {
    const { shown, collapsed: current } = latestFind.current;
    if (!shown || !shown.has(item) || current.has(item) === collapsed) return;
    const items = new Set(current);
    if (collapsed) items.add(item);
    else items.delete(item);
    setFindCollapsed({ shown, items });
  }, []);
  const expandItem = useCallback(
    (item: number) => {
      if (latestFind.current.shown) {
        collapseWhileFinding(item, false);
        return;
      }
      latestUnfold.current?.(item);
      if (shownStatesRef.current[item]?.collapsed) toggle(item);
    },
    [toggle, collapseWhileFinding],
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
  // Finding across the PR: only the items shown keep rows; the host lays out what's left, and
  // the stream model's rows map through both.
  const kept = useMemo(
    () => (findShown ? keepItems(streamModel, findShown) : null),
    [findShown, streamModel],
  );
  const arranged = useMemo(
    () => arrange(kept?.model ?? streamModel, laidOut, findShown),
    [arrange, kept, streamModel, laidOut, findShown],
  );
  const model = useMemo(
    (): M =>
      kept
        ? {
            ...arranged,
            fromStream: composeRows(kept.fromStream, arranged.fromStream, arranged.rows.length),
          }
        : arranged,
    [kept, arranged],
  );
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
    () =>
      files.map(
        (file, index) =>
          laidOut[index] !== items.files[index] ||
          isFullFile(
            file,
            findShown?.has(index) ? { fullFile: true } : states[index],
            fullByDefault,
          ),
      ),
    [files, laidOut, items.files, states, fullByDefault, findShown],
  );
  const fullFileAvailable = useMemo(
    () =>
      files.map(
        (file, index) => !!items.whole?.[index] || file.gaps.some((gap) => gap.lines > 0),
      ),
    [files, items.whole],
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
      const { view, laidOut, states } = latest.current;
      const state = states[item];
      const file = shownFile(laidOut[item], state);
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
      const { view, laidOut, states } = latest.current;
      const state = states[item];
      const file = shownFile(laidOut[item], state);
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

  // Expanding a collapsed item (fully applied, or collapsed by hand) lands on its header. While
  // finding across the PR, the chevron folds a file away until the results change.
  const toggleCollapsed = useCallback(
    (item: number) => {
      if (latestFind.current.shown) {
        collapseWhileFinding(item, !latestFind.current.collapsed.has(item));
        return;
      }
      if (shownStatesRef.current[item]?.collapsed) setRevealFile(item);
      toggle(item);
    },
    [toggle, collapseWhileFinding],
  );

  /**
   * Shows an item in full or back as hunks, staying on `hunk` (by default the focused one, while
   * it's in view) where it is on screen: in full, the file grows around it. Without one, a file
   * that keeps its layout keeps the stream's place; one that changes it (a Guided card and its
   * whole file) lands on its header.
   */
  const onToggleFullFile = useCallback(
    (item: number, hunk?: number) => {
      // Shown in full while finding across the PR, whatever its own toggle says.
      if (latestFind.current.shown?.has(item)) return;
      const { items, laidOut, states, fullByDefault, focus } = latest.current;
      const state = states[item];
      const file = laidOut[item];
      const swapped = file !== items.files[item];
      const full = swapped || isFullFile(shownFile(file, state), state, fullByDefault);
      update(item, (current) => ({ ...current, fullFile: !full, error: undefined }));

      const stream = streamRef.current;
      const model = arrangedRef.current;
      const stopOf = (at: number) => model?.stops.findIndex((s) => s.file === item && s.hunk === at);
      let at = hunk ?? (focus?.file === item ? focus.hunk : null);
      let offset: number | null = null;
      if (at !== null && stream && model) {
        const index = stopOf(at) ?? -1;
        const stop = model.stops[index];
        const next = model.stops[index + 1];
        const fileEnd =
          model.fileEnds?.[item] ?? model.fileRows[item + 1] ?? model.rows.length;
        const end = (next?.file === item ? next.row : fileEnd) - 1;
        // The button stays on the focused hunk only while it's in view; `f` always does.
        if (stop && (hunk !== undefined || stream.isRangeVisible(stop.row, end))) {
          offset = stream.rowOffset(stop.row);
        } else {
          at = null;
        }
      }
      const other = items.whole?.[item];
      const next = other ? (swapped ? items.files[item] : other) : file;
      const target = at === null ? null : findHunk(next, shownFile(file, state).hunks[at], true);
      if (target === null && !other) return;
      relaidOut.current = true;
      setFocus({ file: item, hunk: target });
      setScrollTarget({ file: item, hunk: target, offset: offset ?? undefined });
    },
    [update],
  );

  const focusStop = useCallback((file: number, hunk: number | null) => {
    setFocus({ file, hunk });
    latest.current.onFocusStop?.(file, hunk);
  }, []);

  // One hunk at a time: the stop shown is the focus. Not told to `onFocusStop`: the host's own
  // focus (a node `n`/`p` went to) may be one the hunk shows along with others.
  const onShown = useCallback((row: number) => {
    const stop = arrangedRef.current?.stops.find((stop) => stop.row === row);
    if (!stop) return;
    setFocus((focus) =>
      focus?.file === stop.file && focus.hunk === stop.hunk
        ? focus
        : { file: stop.file, hunk: stop.hunk },
    );
  }, []);
  // The footer's numbers: the PR's hunks as the progress ring counts them (hunks with something
  // to apply, a file shown as one item as one), numbered in reading order where each first shows
  // (a hunk two Guided cards share keeps its first number). Per item, per hunk of its own (not as
  // laid out in full, nor collapsed): 0 for a hunk that isn't counted.
  const hunkNumbers = useMemo(() => {
    let total = 0;
    for (const file of view.files) {
      total += isSingleItem(file) ? 1 : file.hunks.filter((hunk) => hunk.blocks.length > 0).length;
    }
    const numbers = new Map<string, number>();
    const numberOf = (key: string) => {
      let number = numbers.get(key);
      if (number === undefined) {
        number = Math.min(total, numbers.size + 1);
        numbers.set(key, number);
      }
      return number;
    };
    const perItem = items.files.map((file, item) => {
      const index = source?.[item] ?? item;
      const whole = view.files[index];
      if (!whole || isSingleItem(whole) || isSingleItem(file)) return [numberOf(`${index}`)];
      return file.hunks.map((hunk) => {
        if (hunk.blocks.length === 0) return 0;
        const at = findHunk(whole, hunk);
        return numberOf(`${index}:${at >= 0 ? at : `@${hunk.newStart}`}`);
      });
    });
    return { perItem, total };
  }, [view, items.files, source]);
  // One hunk at a time: the rows shown, which ⌘F searches.
  const [slice, setSlice] = useState<ShownSlice | null>(null);
  const onSlice = useCallback(
    (next: ShownSlice | null) => setSlice((shown) => (sameSlice(shown, next) ? shown : next)),
    [],
  );
  const streamProps = useMemo(
    () => ({ single: oneHunk, onShown, hunkNumbers, onSlice }),
    [oneHunk, onShown, hunkNumbers, onSlice],
  );

  // ⌘F's matches: one hunk at a time in the slice shown, else in the stream (the files with a
  // match, once the core answered), lines still loading counted from what it found.
  const findQuery = oneHunk ? (find.query.phrase ? find.query : null) : across.query;
  const found = useFindMatches({
    active,
    state: find,
    query: findQuery,
    rows: model.rows,
    scope: oneHunk ? (slice?.rows ?? NO_ROWS) : null,
    foundIn: oneHunk ? null : across.foundIn,
    streamRef,
  });
  const currentMatch = found.current;
  const rowFind: RowFind | null = useMemo(
    () =>
      find.open && findQuery?.phrase
        ? {
            query: findQuery,
            current: currentMatch
              ? { key: currentMatch.key, occurrence: currentMatch.occurrence }
              : null,
            shown: findShown,
          }
        : null,
    [find.open, findQuery, currentMatch, findShown],
  );

  /** The blocks of a display hunk of an item (as shown), or (with `hunk` null) the item's own. */
  const blocksOf = useCallback(
    (item: number, hunk: number | null): readonly number[] => {
      const { view, items, laidOut, states } = latest.current;
      if (hunk === null) {
        return items.blocks?.[item] ?? view.files[fileOf(item)].blocks.map((_, index) => index);
      }
      return shownFile(laidOut[item], states[item]).hunks[hunk]?.blocks ?? [];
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

  // Reopened blocks' labels (story 211): which mode shows, and their own eyes.
  const rowReopened: RowReopened | undefined = useMemo(
    () =>
      itemReopened && reviewNumber !== undefined
        ? {
            blocks: itemReopened,
            number: reviewNumber,
            peek,
            onApply: (item, block) =>
              latest.current.review?.setApplied(fileOf(item), [block], true),
          }
        : undefined,
    [itemReopened, reviewNumber, peek, fileOf],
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
      fullFileAvailable,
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
      reopened: rowReopened,
      editor,
      threads,
      find: rowFind,
    }),
    [
      files,
      shownStates,
      fullFile,
      fullFileAvailable,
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
      rowReopened,
      editor,
      threads,
      rowFind,
    ],
  );

  // `v` applied a hunk and picked the next one, or `f` toggled a file in full: scroll to that
  // hunk once the stream shows the change (before it's painted: one hunk at a time would show the
  // wrong slice for a frame).
  useLayoutEffect(() => {
    if (!scrollTarget) return;
    const stream = streamRef.current;
    const stop = model.stops.find(
      (stop) => stop.file === scrollTarget.file && stop.hunk === scrollTarget.hunk,
    );
    if (stream && stop) {
      if (stop.hunk === null) stream.scrollToFile(stop.file);
      else stream.scrollToRow(stop.row, "content", scrollTarget.offset);
    } else if (stream && scrollTarget.hunk === null && model.fileRows[scrollTarget.file] >= 0) {
      stream.scrollToFile(scrollTarget.file);
    }
    setScrollTarget(null);
  }, [model, scrollTarget]);

  // "Show in Changes" from a thread in Discussions: scroll to the thread (the line above it too).
  // A thread in a collapsed (viewed) item opens it first; one the diff doesn't show (outdated, or
  // in a folded section) lands on its file.
  const threadReveal = threadsSource?.reveal ?? null;
  const onThreadRevealed = threadsSource?.onRevealed;
  const threadData = threadsSource?.data ?? null;
  const expandedForThread = useRef<string | null>(null);
  useEffect(() => {
    // Once the Changes tab shows: a hidden stream can't scroll.
    if (!threadReveal || !onThreadRevealed || !active) return;
    const stream = streamRef.current;
    const rows = arrangedRef.current?.rows;
    if (!stream || !rows) return;
    const id = threadReveal.threadId;
    const index = rows.findIndex((row) => {
      if (row.type !== "thread") return false;
      const { item } = row as Extract<Row, { type: "thread" }>;
      return item.kind === "thread"
        ? item.thread.id === id
        : item.threads.some((thread) => thread.id === id);
    });
    if (index >= 0) {
      const above = (rows[index - 1] as Row | undefined)?.type === "line" ? index - 1 : index;
      stream.scrollToRow(above);
      onThreadRevealed();
      return;
    }
    const thread = [...(threadData?.placed ?? []), ...(threadData?.outdated ?? [])].find(
      (other) => other.id === id,
    );
    const path = thread
      ? thread.position.kind === "placed"
        ? thread.position.path
        : thread.origin.path
      : null;
    const item = path
      ? files.findIndex((file) => file.path === path || file.oldPath === path)
      : -1;
    if (item >= 0 && shownStatesRef.current[item]?.collapsed && expandedForThread.current !== id) {
      expandedForThread.current = id;
      expandItem(item);
      return;
    }
    if (item >= 0 && model.fileRows[item] !== undefined) stream.scrollToFile(item);
    onThreadRevealed();
  }, [threadReveal, onThreadRevealed, threadData, model, files, expandItem, active]);

  // ⌘O's Jump to change: the hunk of the file holding the line, else the nearest one (its first
  // without a line), focused and scrolled to, the line itself when it's a row. A viewed (collapsed)
  // item opens first. In the Guided view the file's cards are all looked through.
  const expandedForLine = useRef<LineReveal | null>(null);
  useEffect(() => {
    if (!revealLine || !onLineRevealed || !active) return;
    const stream = streamRef.current;
    const arranged = arrangedRef.current;
    if (!stream || !arranged) return;
    const { path, line } = revealLine;
    let best: { item: number; hunk: number; distance: number } | null = null;
    files.forEach((file, item) => {
      if (file.path !== path) return;
      file.hunks.forEach((hunk, index) => {
        const start = hunk.newStart;
        const end = hunk.newStart + Math.max(hunk.newLines, 1) - 1;
        const distance =
          line === null ? 0 : line < start ? start - line : line > end ? line - end : 0;
        if (!best || distance < best.distance) best = { item, hunk: index, distance };
      });
    });
    const found = best as { item: number; hunk: number; distance: number } | null;
    if (!found) {
      // Shown as a single item (binary, noise), or not in this view: its header.
      const item = files.findIndex((file) => file.path === path);
      if (item >= 0 && arranged.fileRows[item] !== undefined) stream.scrollToFile(item);
      onLineRevealed();
      return;
    }
    if (shownStatesRef.current[found.item]?.collapsed && expandedForLine.current !== revealLine) {
      expandedForLine.current = revealLine;
      expandItem(found.item);
      return;
    }
    const rows = arranged.rows;
    const lineRow =
      line !== null && found.distance === 0
        ? rows.findIndex((row) => {
            if (row.type !== "line") return false;
            const { file, line: shown } = row as Extract<Row, { type: "line" }>;
            return file === found.item && shown.newLine === line;
          })
        : -1;
    const stop = arranged.stops.find((s) => s.file === found.item && s.hunk === found.hunk);
    setFocus({ file: found.item, hunk: found.hunk });
    if (lineRow >= 0) stream.scrollToRow(lineRow);
    else if (stop) stream.scrollToRow(stop.row);
    onLineRevealed();
  }, [revealLine, onLineRevealed, files, model, active, expandItem]);

  // An item was expanded: put its header at the top, on the rebuilt rows (`scrollToFile` settles
  // again once the rows around it are measured).
  useEffect(() => {
    if (revealFile === null) return;
    if (model.fileRows[revealFile] !== undefined) streamRef.current?.scrollToFile(revealFile);
    setRevealFile(null);
  }, [model, revealFile]);

  // Every focus is a visit (`f` lays the current one out anew); another diff (a revision, hiding
  // whitespace) starts over.
  const diffKey = `${view.commits.mergeBase}..${view.commits.head} ${JSON.stringify(view.options)}`;
  useEffect(() => {
    visits.current = NO_VISITS;
  }, [diffKey]);
  useEffect(() => {
    if (focus) {
      visits.current = relaidOut.current
        ? replaceVisit(visits.current, focus)
        : visit(visits.current, focus);
    }
    relaidOut.current = false;
  }, [focus]);

  const walkVisits = useCallback(
    (step: 1 | -1, newItem = false) => {
      const stream = streamRef.current;
      const model = arrangedRef.current;
      const { focus } = latest.current;
      if (!stream || !model || !focus) return false;
      const { stops, fileRows, fileEnds, rows } = model;
      const fileEnd = (file: number) => fileEnds?.[file] ?? fileRows[file + 1] ?? rows.length;
      const hasRows = (file: number) =>
        fileRows[file] !== undefined && fileRows[file] < fileEnd(file);
      // Only from the focus while any of it is in view: keys move on from what is, otherwise.
      const index = stops.findIndex((stop) => sameFocus(stop, focus));
      const inView =
        index >= 0
          ? stream.isRangeVisible(
              stops[index].row,
              Math.min(stops[index + 1]?.row ?? rows.length, fileEnd(stops[index].file)) - 1,
            )
          : focus.hunk === null &&
            hasRows(focus.file) &&
            stream.isRangeVisible(fileRows[focus.file], fileRows[focus.file]);
      if (!inView) return false;
      const collapsed = (file: number) => !!shownStatesRef.current[file]?.collapsed;
      const available = (entry: Focus) =>
        stops.some((stop) => sameFocus(stop, entry)) ||
        // An item's header, or a hunk of an item collapsed since (viewed): it opens.
        (hasRows(entry.file) && (entry.hunk === null || collapsed(entry.file)));
      const target = walk(visits.current, step, available, newItem);
      if (!target) return false;
      visits.current = { ...visits.current, at: target.at };
      const { file, hunk } = target.focus;
      const stop = stops.find((stop) => sameFocus(stop, target.focus));
      focusStop(file, hunk);
      if (stop && hunk !== null) {
        stream.scrollToRow(stop.row);
      } else if (stop || hunk === null) {
        stream.scrollToFile(file);
      } else {
        expandItem(file);
        setScrollTarget({ file, hunk });
      }
      return true;
    },
    [focusStop, expandItem],
  );

  // j/k: hunks (and items shown as a single item); v: apply and move on. In stream order, after
  // the visits.
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.metaKey || event.ctrlKey || event.altKey || isEditable(event.target)) return;
      const stream = streamRef.current;
      const keys = flags ? ["j", "k", "v", "f"] : ["j", "k", "f"];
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
        // Back to where a jump came from (and forward again) first.
        if (walkVisits(event.key === "j" ? 1 : -1)) return;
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
      // v, f: the current hunk is the focus while it's in view, else the one at the top of the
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
      if (event.key === "f") {
        // Its file in full (or back to hunks), staying on the hunk: one hunk at a time then
        // shows the whole file. A file shown as one item has nothing more to show.
        if (target.hunk !== null && fullFileAvailable[target.file]) {
          onToggleFullFile(target.file, target.hunk);
        }
        return;
      }
      if (!flags) return;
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
  }, [
    active,
    model,
    focus,
    flags,
    blocksOf,
    fileOf,
    onToggleApplied,
    onToggleFullFile,
    fullFileAvailable,
    focusStop,
    walkVisits,
  ]);

  // The right-click menu: links to the line (or the selected lines) and the file, the path.
  const [copied, setCopied] = useState<Notice | null>(null);
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(null), 2500);
    return () => window.clearTimeout(timer);
  }, [copied]);
  const menuState = useRef({ links, files, comments, commits: view.commits });
  menuState.current = { links, files, comments, commits: view.commits };
  const onContextMenu = useCallback((event: ReactMouseEvent<HTMLElement>) => {
    const target = (event.target as HTMLElement).closest<HTMLElement>("[data-key]");
    const key = target?.dataset.key;
    const row = key ? arrangedRef.current?.rows.find((other) => other.key === key) : undefined;
    if (!row) return;
    event.preventDefault();
    const { links, files, comments, commits } = menuState.current;
    const file = files[row.file];
    if (!file) return;
    const copy = (text: string, what: string) => () =>
      void copyText(text).then((ok) =>
        setCopied({
          id: Date.now(),
          tone: ok ? "info" : "error",
          message: ok ? `Copied ${what}.` : "Couldn't copy to the clipboard.",
        }),
      );
    const selected = window.getSelection()?.toString() ?? "";
    // The line (or the selection holding it), on the side it's on.
    let lines: LineSpan | null = null;
    if (row.type === "line") {
      const { line } = row as Extract<Row, { type: "line" }>;
      const side = line.kind === "removed" ? "LEFT" : "RIGHT";
      const number = side === "LEFT" ? line.oldLine : line.newLine;
      if (number !== null) {
        const range = comments?.selection;
        lines =
          range && range.file === row.file && range.side === side && range.start <= number &&
          number <= range.end
            ? { side, start: range.start, end: range.end }
            : { side, start: number, end: number };
      }
    }
    const oldSide = lines?.side === "LEFT";
    const path = oldSide ? (file.oldPath ?? file.path) : (file.newPath ?? file.path);
    const commit = oldSide || !file.newPath ? commits.mergeBase : commits.head;
    const what = lines
      ? lines.end > lines.start
        ? `lines ${lines.start}–${lines.end}`
        : `line ${lines.start}`
      : "the file";
    void (async () => {
      const prLink = links?.prUrl ? await prFilesLink(links.prUrl, file.path, lines ?? undefined) : null;
      const filePrLink = links?.prUrl && lines ? await prFilesLink(links.prUrl, file.path) : null;
      const entries: (MenuEntry | null)[] = [];
      if (selected.trim()) entries.push({ text: "Copy", action: copy(selected, "the text") }, null);
      if (prLink) {
        entries.push({ text: `Copy Link to ${capitalize(what)}`, action: copy(prLink, `the link to ${what}`) });
      }
      if (links) {
        entries.push({
          text: `Copy Permalink to ${capitalize(what)}`,
          action: copy(permalink(links.repoUrl, commit, path, lines ?? undefined), `the permalink to ${what}`),
        });
      }
      if (lines) {
        entries.push(null);
        if (filePrLink) {
          entries.push({ text: "Copy Link to File", action: copy(filePrLink, "the link to the file") });
        }
        if (links) {
          entries.push({
            text: "Copy Permalink to File",
            action: copy(permalink(links.repoUrl, commit, path), "the permalink to the file"),
          });
        }
      }
      if (entries.length > 0 && entries[entries.length - 1] !== null) entries.push(null);
      entries.push({ text: "Copy Path", action: copy(path, "the path") });
      await popUpMenu({ x: event.clientX, y: event.clientY }, entries);
    })().catch(() => {});
  }, []);

  const banners = (
    <>
      {find.open && (
        <FindBar
          state={find}
          found={found}
          across={oneHunk ? null : across}
          scope={oneHunk ? (slice?.whole ? "file" : "hunk") : "pr"}
        />
      )}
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
    walkVisits,
    comments,
    editor,
    overlay: (
      <>
        {openInEditor.toast}
        {copied && <Toast notice={copied} onDismiss={() => setCopied(null)} />}
      </>
    ),
    banners,
    streamProps,
    onContextMenu,
    viewed:
      oneHunk || findShown
        ? null
        : {
            count: collapse.viewed.count,
            expanded: collapse.viewed.expanded,
            setExpanded: collapse.setViewedExpanded,
          },
    finding: findShown,
  };
}

const EMPTY_ITEMS: ReadonlySet<number> = new Set();
const NO_ROWS: readonly number[] = [];

function sameSlice(a: ShownSlice | null, b: ShownSlice | null): boolean {
  if (a === b) return true;
  if (!a || !b || a.whole !== b.whole || a.rows.length !== b.rows.length) return false;
  return a.rows.every((row, index) => row === b.rows[index]);
}

/**
 * The Changes toolbar, the same in both views (story 213). Left: the diff, "18 files +21 −981
 * (4 reopened)". Right: the review's progress, "4 files left ◯ 86%". The view's controls as icons
 * (`end`, then `children`), one hunk at a time, the view options and the sidebar toggle go at the
 * right end of the PR's tab strip while the Changes tab shows (`PrTabBarSlot`); outside a PR's
 * Changes tab they stay at this toolbar's right end.
 */
export function ViewerToolbar({
  view,
  progress,
  children,
  end,
  sidebar,
  viewedFold,
  active = false,
}: {
  view: DiffView | null;
  progress: ReviewProgressSummary | null;
  /** Visible and receiving keyboard shortcuts: `x` expands or collapses the viewed files. */
  active?: boolean;
  /** Expand or collapse every viewed file; absent when there are none (or one hunk at a time). */
  viewedFold?: ViewedFold | null;
  /** Right-side controls, after `end`: the view switches. */
  children?: ReactNode;
  /** Right-side extras, first on that side. */
  end?: ReactNode;
  sidebar: { open: boolean; label: string; onToggle: () => void };
}) {
  const fold = useRef(viewedFold);
  fold.current = viewedFold;
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.key !== "x") return;
      if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
      if (isEditable(event.target)) return;
      const current = fold.current;
      if (!current || current.count === 0) return;
      event.preventDefault();
      current.toggle();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active]);
  const slot = useContext(PrTabBarSlot);
  const controls = (
    <>
      {end}
      {children}
      {viewedFold && viewedFold.count > 0 && (
        <ToolbarIconButton
          label={
            viewedFold.expanded
              ? "Collapse viewed files (x)"
              : `Expand ${viewedFold.count} viewed ${viewedFold.count === 1 ? "file" : "files"} (x)`
          }
          pressed={viewedFold.expanded}
          onClick={viewedFold.toggle}
        >
          {viewedFold.expanded ? <FoldIcon size={14} /> : <UnfoldIcon size={14} />}
        </ToolbarIconButton>
      )}
      <OneHunkToggle />
      <ViewOptions />
      <ToolbarIconButton
        data-viewer-panel-toggle
        label={sidebar.label}
        active={sidebar.open}
        onClick={sidebar.onToggle}
      >
        <SidebarIcon />
      </ToolbarIconButton>
    </>
  );
  return (
    <div className="no-scrollbar flex h-9 min-w-0 shrink-0 items-center gap-3 overflow-x-auto border-b border-separator px-4">
      {view && (
        <div className="flex shrink-0 select-none items-center gap-2 text-xs">
          <span className="tabular-nums text-muted">
            {view.files.length} {view.files.length === 1 ? "file" : "files"}
          </span>
          <Counts additions={view.additions} deletions={view.deletions} />
          {!!progress?.reopened && (
            <span
              className="text-warning"
              title="Changes you viewed before moving to this revision that were reworked since"
            >
              ({progress.reopened} reopened)
            </span>
          )}
        </div>
      )}
      <div className="ml-auto flex shrink-0 select-none items-center gap-2 text-xs">
        {view && progress && <ReviewMeter progress={progress} />}
        {slot === undefined && <div className="flex shrink-0 items-center gap-2">{controls}</div>}
      </div>
      {slot && createPortal(controls, slot)}
    </div>
  );
}

type ViewedState = ReviewStream<ArrangedModel>["viewed"];

/**
 * Reports a stream's viewed files (with `also`, the host's own viewed groups: the Guided view's
 * sections) up to the toolbar's "expand / collapse viewed files", as one control.
 */
export function useViewedFoldReport(
  viewed: ViewedState,
  also: ViewedState,
  report: (fold: ViewedFold | null) => void,
) {
  const parts = [viewed, also].filter((part): part is NonNullable<ViewedState> => !!part);
  const count = parts.reduce((sum, part) => sum + part.count, 0);
  const expanded = count > 0 && parts.every((part) => part.count === 0 || part.expanded);
  const latest = useRef(parts);
  latest.current = parts;
  const enabled = viewed !== null;
  useLayoutEffect(() => {
    report(
      enabled
        ? {
            count,
            expanded,
            toggle: () => latest.current.forEach((part) => part.setExpanded(!expanded)),
          }
        : null,
    );
  }, [enabled, count, expanded, report]);
  useEffect(() => () => report(null), [report]);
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
      <Kbd>p</Kbd> {second} <span className="mx-1" /> <Kbd>f</Kbd> full file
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

function capitalize(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}
