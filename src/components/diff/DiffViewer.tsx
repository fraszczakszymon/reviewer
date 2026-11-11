/**
 * The diff viewer: a slim toolbar, the file tree and the continuous stream of every changed file.
 * The PR around it (title, branches, revision) is the host's header; the toolbar holds the
 * counts, "Hide whitespace", the file tree toggle and whatever the host adds (`toolbarExtras`).
 *
 * It renders whatever `source` names: today a branch compared with the default branch (the
 * temporary entry point in the repository view), and a followed PR's pinned revision once those
 * exist (`{ kind: "revision", commits }`). Everything the reviewer expands or toggles is kept
 * here for as long as the viewer stays mounted; context and full files are read lazily, file by
 * file, as they're asked for or scroll into view.
 *
 * With `review` (a followed PR), hunks and files can be **applied**: the eye in each hunk header
 * and file header applies or un-applies it, applied blocks render as resulting code, holding ⌥
 * shows them as diffs again (peek), and progress shows per file and for the PR. Applied state is
 * loaded with the diff and changed optimistically (see `review.ts`). Fully applied files collapse
 * to their header (`appliedCollapse.ts`), inherited blocks name their source, blocks that changed
 * since they were applied show a diff of the diffs (`reopened.tsx`), and the toolbar counts the
 * lines left to apply (`linesLeft.tsx`).
 *
 * Keyboard: `j`/`k` move between hunks, `n`/`p` between files, `v` applies the current hunk and
 * moves to the next unapplied one, `⌥` (held) peeks.
 *
 * With `drafts` (ticket 12), lines can be commented: the gutter's "+", line selection and `c`
 * open a comment box, and the PR's drafts show inline (see `../drafts/useComments.ts`).
 *
 * With `review`, each file header's code button and `o` open the file at the line in the editor,
 * at the pinned head (ticket 13, `openInEditor.tsx`).
 * With `threads` (ticket 14), the PR's review threads show inline under their lines, before the
 * drafts there, and the ones that can't be placed are listed in an Outdated section above the
 * stream (see `../threads/`).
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
} from "react";
import {
  core,
  errorMessage,
  type AppliedState,
  type DiffCommits,
  type DiffFile,
  type DiffLine,
  type DiffOptions,
  type DiffView,
  type RepositoryId,
  type ReviewState,
} from "../../lib/core";
import { useNoiseVersion } from "../../lib/noiseVersion";
import { useComments, type DraftsSource } from "../drafts/useComments";
import { OutdatedThreads } from "../threads/OutdatedThreads";
import { useThreads, type ThreadsSource } from "../threads/useThreads";
import { Button, IconButton, Kbd } from "../ui";
import "./diff.css";
import { DiffStream, type StreamHandle } from "./DiffStream";
import { useAppliedCollapse } from "./appliedCollapse";
import { FileTree } from "./FileTree";
import { Highlighter, languageOf } from "./highlight";
import { TreeIcon } from "./icons";
import {
  EXPAND_STEP,
  buildModel,
  isFullFile,
  revealed,
  shownFile,
  type FileState,
  type Stop,
} from "./model";
import { LinesLeft, blockLineCounts, linesLeft } from "./linesLeft";
import { useOpenInEditor } from "./openInEditor";
import { FULL_FILES_BY_DEFAULT, usePreference } from "./preferences";
import { withReopened, type ReopenedRowContext } from "./reopened";
import {
  blockKey,
  fileProgress,
  fileState,
  reviewProgress,
  stateOf,
  useReview,
  type AppliedFlags,
  type ReviewProgressSummary,
  type ReviewTarget,
} from "./review";
import { Counts, type ExpandDirection, type RowContext, type RowReview } from "./rows";

/** What to diff. */
export type DiffSource =
  /** Two refs resolved locally (the temporary branch comparison). */
  | { kind: "refs"; baseRef: string; headRef: string }
  /** A revision: a followed PR's pinned revision. */
  | { kind: "revision"; commits: DiffCommits };

/**
 * "Hide whitespace" (GitHub's `?w=1`): one global preference, remembered on this Mac. Every
 * mounted viewer follows it, so flipping it in one PR tab reloads the others too.
 */
export const HIDE_WHITESPACE = "viewer.hideWhitespace";

type Load =
  | { state: "loading" }
  | { state: "ready"; view: DiffView; review: ReviewState | null }
  | { state: "error"; message: string };

function loadDiff(
  repository: RepositoryId,
  source: DiffSource,
  options: DiffOptions,
): Promise<DiffView> {
  return source.kind === "refs"
    ? core.diffBetween(repository, source.baseRef, source.headRef, options)
    : core.diffRevision(repository, source.commits, options);
}

export function DiffViewer({
  repositoryId,
  source,
  active,
  toolbarExtras,
  onViewChange,
  review,
  hunkActions,
  fileActions,
  drafts,
  threads,
}: {
  repositoryId: RepositoryId;
  source: DiffSource;
  /** Visible and receiving keyboard shortcuts. */
  active: boolean;
  /** Extra toolbar content, on its left after the review progress. */
  toolbarExtras?: ReactNode;
  /** Told about each loaded view, and null while loading or after an error (e.g. tab counts). */
  onViewChange?: (view: DiffView | null) => void;
  /** The followed PR whose pinned revision `source` is: enables applying. */
  review?: ReviewTarget;
  hunkActions?: RowContext["hunkActions"];
  fileActions?: RowContext["fileActions"];
  /** The review's drafts (ticket 12): commenting, and drafts shown inline. Needs `review`. */
  drafts?: DraftsSource;
  /** The PR's review threads (ticket 14), placed on the revision shown. Needs `review`. */
  threads?: ThreadsSource;
}) {
  const [load, setLoad] = useState<Load>({ state: "loading" });
  const [attempt, setAttempt] = useState(0);
  const [hideWhitespace, setHideWhitespace] = usePreference(HIDE_WHITESPACE, false);
  const [progress, setProgress] = useState<ReviewProgressSummary | null>(null);
  const sourceKey = JSON.stringify(source);
  const reviewNumber = review?.number ?? null;
  // Saving the repository's noise settings changes which files are noise: reload.
  const noiseVersion = useNoiseVersion(repositoryId);

  useEffect(() => {
    let cancelled = false;
    setLoad({ state: "loading" });
    setProgress(null);
    // The diff first: the review state is matched against the same (cached) diff in the core.
    // Hiding whitespace changes the hunks, never the blocks, so the review state is the same.
    loadDiff(repositoryId, JSON.parse(sourceKey) as DiffSource, {
      ignoreWhitespace: hideWhitespace,
    })
      .then(async (view) => ({
        view,
        review: reviewNumber === null ? null : await core.reviewState(repositoryId, reviewNumber),
      }))
      .then(
        ({ view, review }) => !cancelled && setLoad({ state: "ready", view, review }),
        (error) => !cancelled && setLoad({ state: "error", message: errorMessage(error) }),
      );
    return () => {
      cancelled = true;
    };
  }, [repositoryId, sourceKey, hideWhitespace, reviewNumber, attempt, noiseVersion]);

  const [treeOpen, setTreeOpen] = usePreference("viewer.fileTreeOpen", true);
  const view = load.state === "ready" ? load.view : null;

  const onViewChangeRef = useRef(onViewChange);
  onViewChangeRef.current = onViewChange;
  useEffect(() => {
    onViewChangeRef.current?.(view);
  }, [view]);

  return (
    <div className="flex h-full flex-col">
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
        {toolbarExtras}
        <div className="ml-auto flex shrink-0 items-center gap-3">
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
            label={treeOpen ? "Hide file tree" : "Show file tree"}
            onClick={() => setTreeOpen(!treeOpen)}
            className={clsx(treeOpen && "text-fg")}
          >
            <TreeIcon />
          </IconButton>
        </div>
      </div>

      {load.state === "loading" ? (
        <Centered>Computing the diff…</Centered>
      ) : load.state === "error" ? (
        <Centered>
          <p className="selectable max-w-lg text-danger">{load.message}</p>
          <Button className="mt-3" onClick={() => setAttempt((n) => n + 1)}>
            Try again
          </Button>
        </Centered>
      ) : load.view.files.length === 0 ? (
        <Centered>No changes: the branches point at the same content.</Centered>
      ) : (
        <LoadedDiff
          key={`${sourceKey}:${load.view.options.ignoreWhitespace}`}
          repositoryId={repositoryId}
          view={load.view}
          review={review && load.review ? { target: review, initial: load.review } : null}
          active={active}
          treeOpen={treeOpen}
          onProgress={setProgress}
          hunkActions={hunkActions}
          fileActions={fileActions}
          drafts={drafts}
          threads={threads}
        />
      )}
    </div>
  );
}

function Centered({ children }: { children: ReactNode }) {
  return (
    <div className="flex flex-1 flex-col items-center justify-center p-8 text-center text-muted">
      {children}
    </div>
  );
}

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

/** `flags` with `blocks` of one file applied, to look ahead before the state updates. */
function withApplied(flags: AppliedFlags, file: number, blocks: readonly number[]): AppliedFlags {
  const next = [...flags];
  next[file] = [...flags[file]];
  for (const block of blocks) next[file][block] = true;
  return next;
}

function LoadedDiff({
  repositoryId,
  view,
  review: reviewSource,
  active,
  treeOpen,
  onProgress,
  hunkActions,
  fileActions,
  drafts,
  threads: threadsSource,
}: {
  repositoryId: RepositoryId;
  view: DiffView;
  review: { target: ReviewTarget; initial: ReviewState } | null;
  active: boolean;
  treeOpen: boolean;
  onProgress: (progress: ReviewProgressSummary | null) => void;
  hunkActions?: RowContext["hunkActions"];
  fileActions?: RowContext["fileActions"];
  drafts?: DraftsSource;
  threads?: ThreadsSource;
}) {
  const [fullByDefault] = usePreference(FULL_FILES_BY_DEFAULT, false);
  const [states, setStates] = useState<Record<number, FileState>>({});
  const [activeFile, setActiveFile] = useState(0);
  const [focus, setFocus] = useState<{ file: number; hunk: number | null } | null>(null);
  /** Where `v` moves to, once the stream shows the hunk it just applied. */
  const [scrollTarget, setScrollTarget] = useState<{ file: number; hunk: number | null } | null>(
    null,
  );
  const streamRef = useRef<StreamHandle>(null);
  const highlighter = useMemo(() => new Highlighter(), []);

  const review = useReview(
    repositoryId,
    reviewSource?.target ?? null,
    view.files,
    reviewSource?.initial ?? null,
    view.commits.head,
  );
  const reviewNumber = reviewSource?.target.number;
  const peek = usePeek(active && review !== null);
  const flags = review?.flags ?? null;
  const anyApplied = useMemo(() => !!flags?.some((file) => file.some(Boolean)), [flags]);

  // Latest values for callbacks that must stay stable (rows are memoized on them).
  const latest = useRef({ view, states, fullByDefault, review });
  latest.current = { view, states, fullByDefault, review };
  const inFlight = useRef(new Set<number>());

  const files = useMemo(
    () => view.files.map((file, index) => shownFile(file, states[index])),
    [view, states],
  );

  const update = useCallback(
    (file: number, change: (state: FileState) => FileState) =>
      setStates((current) => ({ ...current, [file]: change(current[file] ?? {}) })),
    [],
  );
  // Fully applied files render collapsed unless expanded by hand.
  const collapse = useAppliedCollapse(flags, states, update);
  const shownStates = collapse.states;

  // Reopened blocks show as a diff of diffs unless switched to their normal diff.
  const [plainDiff, setPlainDiff] = useState<ReadonlySet<string>>(() => new Set());
  const showsDiffOfDiffs = useCallback(
    (file: number, block: number) => {
      const id = view.files[file]?.blocks[block]?.id;
      return !id || !plainDiff.has(blockKey(id));
    },
    [view, plainDiff],
  );
  const reopened = review?.reopened ?? null;

  const baseModel = useMemo(
    () =>
      withReopened(
        buildModel(
          view.files,
          shownStates,
          fullByDefault,
          flags ? { flags, peek: peek && anyApplied } : null,
        ),
        reopened,
        showsDiffOfDiffs,
      ),
    [view, shownStates, fullByDefault, flags, peek, anyApplied, reopened, showsDiffOfDiffs],
  );
  // Review threads (ticket 14) go in as rows of their own, after reopened blocks; drafts and the
  // comment box (ticket 12) after them, below the threads of their line.
  const {
    model: threadModel,
    threads,
    outdated: outdatedThreads,
  } = useThreads({
    source: reviewSource ? threadsSource : undefined,
    view,
    files,
    states: shownStates,
    baseModel,
  });
  const { model, comments } = useComments({
    repositoryId,
    number: reviewSource?.target.number ?? null,
    view,
    files,
    states: shownStates,
    baseModel: threadModel,
    active,
    source: drafts,
    focus,
    streamRef,
    onExpandFile: collapse.toggleCollapsed,
  });
  // "Open in <editor>" (ticket 13): the file headers' button, `o`, and a toast saying where.
  const openInEditor = useOpenInEditor({
    repositoryId,
    number: reviewSource?.target.number ?? null,
    files,
    rows: model.rows,
    focus,
    selection: comments?.selection ?? null,
    active,
  });
  const editor = openInEditor.editor;
  const languages = useMemo(() => view.files.map((file) => languageOf(file.path)), [view]);
  const fullFile = useMemo(
    () => files.map((file, index) => isFullFile(file, states[index], fullByDefault)),
    [files, states, fullByDefault],
  );

  /** Run one read for a file, flagging it busy and recording a failure on the file. */
  const read = useCallback(
    async <T,>(
      file: number,
      run: () => Promise<T>,
      apply: (state: FileState, value: T) => FileState,
    ) => {
      if (inFlight.current.has(file)) return;
      inFlight.current.add(file);
      update(file, (state) => ({ ...state, busy: true, error: undefined }));
      try {
        const value = await run();
        update(file, (state) => ({ ...apply(state, value), busy: false }));
      } catch (error) {
        update(file, (state) => ({ ...state, busy: false, error: errorMessage(error) }));
      } finally {
        inFlight.current.delete(file);
      }
    },
    [update],
  );

  const withLines = (state: FileState, lines: DiffLine[]): Map<number, DiffLine> => {
    const context = new Map(state.context);
    for (const line of lines) if (line.newLine !== null) context.set(line.newLine, line);
    return context;
  };

  const onNeedFullFile = useCallback(
    (fileIndex: number) => {
      const { view, states } = latest.current;
      const state = states[fileIndex];
      const file = shownFile(view.files[fileIndex], state);
      if (state?.fullLoaded || state?.error || !file.newPath) return;
      const request = { commit: view.commits.head, path: file.newPath, gaps: file.gaps };
      void read(
        fileIndex,
        () => core.diffFullFile(repositoryId, request),
        (state, gaps) => ({ ...state, context: withLines(state, gaps.flat()), fullLoaded: true }),
      );
    },
    [read, repositoryId],
  );

  const onExpand = useCallback(
    (fileIndex: number, gapIndex: number, direction: ExpandDirection) => {
      const { view, states } = latest.current;
      const state = states[fileIndex];
      const file = shownFile(view.files[fileIndex], state);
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
        update(fileIndex, reveal);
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
        fileIndex,
        () => core.diffContext(repositoryId, request),
        (state, lines) => reveal({ ...state, context: withLines(state, lines) }),
      );
    },
    [read, update, repositoryId],
  );

  /** A file just expanded: once the stream shows its rows, its header goes to the top. */
  const [revealFile, setRevealFile] = useState<number | null>(null);

  const onShowNoise = useCallback(
    (fileIndex: number, show: boolean) => {
      const { view, states } = latest.current;
      if (show) setRevealFile(fileIndex);
      if (!show || states[fileIndex]?.loaded) {
        update(fileIndex, (state) => ({ ...state, showNoise: show }));
        return;
      }
      const path = view.files[fileIndex].path;
      void read(
        fileIndex,
        () => core.diffFile(repositoryId, view.commits, path, view.options),
        (state, loaded: DiffFile) => ({ ...state, loaded, showNoise: true }),
      ).then(() => setRevealFile(fileIndex));
    },
    [read, update, repositoryId],
  );

  // Expanding a collapsed file (fully applied, or collapsed by hand) lands on its first line.
  const shownStatesRef = useRef(shownStates);
  shownStatesRef.current = shownStates;
  const { toggleCollapsed } = collapse;
  const onToggleCollapsed = useCallback(
    (fileIndex: number) => {
      if (shownStatesRef.current[fileIndex]?.collapsed) setRevealFile(fileIndex);
      toggleCollapsed(fileIndex);
    },
    [toggleCollapsed],
  );

  const onToggleFullFile = useCallback(
    (fileIndex: number) => {
      const { view, fullByDefault } = latest.current;
      update(fileIndex, (state) => ({
        ...state,
        fullFile: !isFullFile(shownFile(view.files[fileIndex], state), state, fullByDefault),
        error: undefined,
      }));
    },
    [update],
  );

  const onFocus = useCallback((file: number, hunk: number | null) => setFocus({ file, hunk }), []);

  /** The blocks of a display hunk (as the file is shown), or of the whole file. */
  const blocksOf = useCallback((fileIndex: number, hunk: number | null): readonly number[] => {
    const { view, states } = latest.current;
    const file = view.files[fileIndex];
    if (hunk === null) return file.blocks.map((_, index) => index);
    return shownFile(file, states[fileIndex]).hunks[hunk]?.blocks ?? [];
  }, []);

  /** Clicking an eye: applies the hunk or file unless it's fully applied, then un-applies it. */
  const onToggleApplied = useCallback(
    (fileIndex: number, hunk: number | null) => {
      const review = latest.current.review;
      if (!review) return;
      const blocks = blocksOf(fileIndex, hunk);
      review.setApplied(fileIndex, blocks, stateOf(review.flags[fileIndex], blocks) !== "applied");
    },
    [blocksOf],
  );

  const fileStates = useMemo(() => flags?.map(fileState) ?? null, [flags]);
  const progress = useMemo(
    () => (flags ? view.files.map((file, index) => fileProgress(file, flags[index])) : null),
    [view, flags],
  );
  const inherited = review?.inherited;
  const rowReview: RowReview | null = useMemo(
    () =>
      flags && fileStates && progress
        ? {
            flags,
            fileStates,
            progress,
            onToggle: onToggleApplied,
            inherited,
            number: reviewNumber,
          }
        : null,
    [flags, fileStates, progress, onToggleApplied, inherited, reviewNumber],
  );

  const reopenedContext: ReopenedRowContext | undefined = useMemo(
    () =>
      reopened && reviewNumber !== undefined
        ? {
            blocks: reopened,
            number: reviewNumber,
            showsDiffOfDiffs,
            onToggleMode: (file, block) => {
              const id = latest.current.view.files[file]?.blocks[block]?.id;
              if (!id) return;
              setPlainDiff((current) => {
                const next = new Set(current);
                if (next.has(blockKey(id))) next.delete(blockKey(id));
                else next.add(blockKey(id));
                return next;
              });
            },
            onApply: (file, block) => latest.current.review?.setApplied(file, [block], true),
          }
        : undefined,
    [reopened, reviewNumber, showsDiffOfDiffs],
  );

  // The PR's progress and the lines left, for the toolbar.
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
      onToggleCollapsed,
      onToggleFullFile,
      onExpand,
      onNeedFullFile,
      onShowNoise,
      onFocus,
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
      onToggleCollapsed,
      onToggleFullFile,
      onExpand,
      onNeedFullFile,
      onShowNoise,
      onFocus,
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
      if (stop.hunk === null) stream.scrollToFile(model.fileRows[stop.file]);
      else stream.scrollToRow(stop.row);
    }
    setScrollTarget(null);
  }, [model, scrollTarget]);

  // A file was expanded: put its header at the top, on the rebuilt rows (`scrollToFile` settles
  // again once the rows around it are measured).
  useEffect(() => {
    if (revealFile === null) return;
    const row = model.fileRows[revealFile];
    if (row !== undefined) streamRef.current?.scrollToFile(row);
    setRevealFile(null);
  }, [model, revealFile]);

  const jumpToFile = useCallback(
    (file: number) => {
      setFocus({ file, hunk: null });
      streamRef.current?.scrollToFile(model.fileRows[file]);
    },
    [model],
  );

  // j/k: hunks (and files shown as a single item); n/p: files; v: apply and move on.
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.metaKey || event.ctrlKey || event.altKey || isEditable(event.target)) return;
      const stream = streamRef.current;
      const keys = flags ? ["j", "k", "n", "p", "v"] : ["j", "k", "n", "p"];
      if (!stream || !keys.includes(event.key)) return;
      event.preventDefault();
      const { stops, fileRows, rows } = model;
      const fileEnd = (file: number) => (fileRows[file + 1] ?? rows.length) - 1;
      const index = focus
        ? stops.findIndex((stop) => stop.file === focus.file && stop.hunk === focus.hunk)
        : -1;
      const current = stops[index] as Stop | undefined;
      // Keys move on from the focus while any of it is in view, otherwise from what's in view.
      const visible =
        current !== undefined &&
        stream.isRangeVisible(
          current.row,
          Math.min(stops[index + 1]?.row ?? rows.length, fileEnd(current.file) + 1) - 1,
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
        setFocus({ file: target.file, hunk: target.hunk });
        if (target.hunk === null) stream.scrollToFile(fileRows[target.file]);
        else stream.scrollToRow(target.row);
      } else if (event.key === "v") {
        if (!flags) return;
        // The current hunk: the focus while it's in view, else the one at the top of the view
        // (or the next one, between files).
        let at = current && visible ? index : -1;
        if (at < 0) {
          const top = stream.topRow();
          const above = stops.findLastIndex((stop) => stop.row <= top);
          at =
            above >= 0 && rows[top]?.file === stops[above].file
              ? above
              : stops.findIndex((stop) => stop.row >= top);
        }
        const target = stops[at];
        if (!target) return;
        // A hunk without blocks (whitespace hidden, its lines aligned differently than in the
        // normal diff) has nothing to apply: never stop on it.
        const stateIn = (flags: AppliedFlags, stop: Stop): AppliedState => {
          const blocks = blocksOf(stop.file, stop.hunk);
          return blocks.length === 0 ? "applied" : stateOf(flags[stop.file], blocks);
        };
        const blocks = blocksOf(target.file, target.hunk);
        if (stateIn(flags, target) !== "applied") onToggleApplied(target.file, target.hunk);
        // The next unapplied hunk after it, wrapping around; judged with the hunk applied.
        const after = withApplied(flags, target.file, blocks);
        let next: Stop | undefined;
        for (let step = 1; step < stops.length && !next; step++) {
          const stop = stops[(at + step) % stops.length];
          if (stateIn(after, stop) !== "applied") next = stop;
        }
        const goal = next ?? target;
        setFocus({ file: goal.file, hunk: goal.hunk });
        if (next) setScrollTarget({ file: next.file, hunk: next.hunk });
      } else {
        const focusedFile = focus?.file;
        const base =
          focusedFile !== undefined &&
          stream.isRangeVisible(fileRows[focusedFile], fileEnd(focusedFile))
            ? focusedFile
            : activeFile;
        const next = event.key === "n" ? base + 1 : base - 1;
        if (next >= 0 && next < fileRows.length) jumpToFile(next);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, model, focus, activeFile, jumpToFile, flags, blocksOf, onToggleApplied]);

  return (
    <div className="flex min-h-0 flex-1">
      {treeOpen && (
        <aside className="flex w-72 shrink-0 flex-col border-r border-separator bg-sidebar/60">
          <div className="min-h-0 flex-1">
            <FileTree
              files={files}
              active={activeFile}
              applied={fileStates}
              onSelect={jumpToFile}
            />
          </div>
          <p className="flex flex-wrap items-center gap-1 border-t border-separator px-3 py-2 text-xs text-subtle">
            <Kbd>j</Kbd>
            <Kbd>k</Kbd> hunks <span className="mx-1" /> <Kbd>n</Kbd>
            <Kbd>p</Kbd> files
            {flags && (
              <>
                <span className="mx-1" /> <Kbd>v</Kbd> apply <span className="mx-1" />
                <Kbd>⌥</Kbd> peek
              </>
            )}
            {comments && (
              <>
                <span className="mx-1" /> <Kbd>c</Kbd> comment
              </>
            )}
            {editor && (
              <>
                <span className="mx-1" /> <Kbd>o</Kbd> open in {editor.name ?? "editor"}
              </>
            )}
          </p>
        </aside>
      )}
      <div className="relative flex min-w-0 flex-1 flex-col">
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
        <div className="min-h-0 flex-1">
          <DiffStream
            ref={streamRef}
            model={model}
            context={context}
            onActiveFileChange={setActiveFile}
          />
        </div>
        {openInEditor.toast}
      </div>
    </div>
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
