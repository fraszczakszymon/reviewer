/**
 * The diff viewer (the Changes tab's tree view): a slim toolbar, the file tree and the continuous
 * stream of every changed file. Everything about reading and reviewing the stream is shared with
 * the Layers view (`ReviewStream.tsx`); this adds the file tree and `n`/`p` between files.
 * The PR around it (title, branches, revision) is the host's header; the toolbar holds the
 * counts, "Hide whitespace", the file tree toggle and whatever the host adds (`toolbarExtras`).
 *
 * It renders whatever `source` names: two refs (`{ kind: "refs" }`), or a revision
 * (`{ kind: "revision", commits }`): a followed PR's pinned revision, or one commit against its
 * parent (the Commits tab's commit view, read-only). Everything the reviewer expands or toggles is kept
 * here for as long as the viewer stays mounted; context and full files are read lazily, file by
 * file, as they're asked for or scroll into view.
 *
 * With `review` (a followed PR), hunks and files can be **applied**: the eye in each hunk header
 * and file header applies or un-applies it, applied blocks render as resulting code, holding ⌥
 * shows them as diffs again (peek), and progress shows per file and for the PR. Applied state is
 * loaded with the diff and changed optimistically (see `review.ts`). Fully applied files collapse
 * to their header (`appliedCollapse.ts`), inherited blocks name their source, blocks that changed
 * since they were applied show what changed since, as code (`since.ts`), and the toolbar counts the
 * lines left to apply (`linesLeft.tsx`).
 *
 * Keyboard: `j`/`k` move between hunks, `n`/`p` between files, `v` applies the current hunk and
 * moves to the next unapplied one, `⌥` (held) peeks. `j`/`k` and `n`/`p` walk back through where
 * you went first (after `v` or a jump, back to where you came from) and forward again, then move
 * on in path order (`visits.ts`).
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
import { useViewerPanel, viewerPanelClass, type ViewerPanel } from "./viewerPanel";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  core,
  errorMessage,
  type DiffCommits,
  type DiffOptions,
  type DiffView,
  type RepositoryId,
  type ReviewState,
} from "../../lib/core";
import { useNoiseVersion } from "../../lib/noiseVersion";
import type { DraftsSource } from "../drafts/useComments";
import type { ThreadsSource } from "../threads/useThreads";
import { Button } from "../ui";
import "./diff.css";
import type { CodeLinks } from "./codeLinks";
import { DiffStream } from "./DiffStream";
import { FileTree } from "./FileTree";
import type { StreamModel } from "./model";
import { usePreference } from "./preferences";
import {
  HIDE_WHITESPACE,
  KeyHints,
  ViewerToolbar,
  isEditable,
  useReviewStream,
  useViewedFoldReport,
  type StreamItems,
  type ViewedFold,
  type RevealRequest,
} from "./ReviewStream";
import { useReview, type ReviewProgressSummary, type ReviewTarget } from "./review";
import type { RowContext } from "./rows";

export { HIDE_WHITESPACE };

/** What to diff. */
export type DiffSource =
  /** Two refs resolved locally (the temporary branch comparison). */
  | { kind: "refs"; baseRef: string; headRef: string }
  /** A revision: a followed PR's pinned revision. */
  | { kind: "revision"; commits: DiffCommits };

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
  links,
  reveal = null,
  emptyMessage = "No changes: the branches point at the same content.",
}: {
  repositoryId: RepositoryId;
  source: DiffSource;
  /** Visible and receiving keyboard shortcuts. */
  active: boolean;
  /** Extra toolbar controls (the view switch), on its right. */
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
  /** Where the code is on GitHub: the right-click menu's links. */
  links?: CodeLinks;
  /** A place to show (⌘O's Jump to change). */
  reveal?: RevealRequest | null;
  /** What an empty diff says. */
  emptyMessage?: string;
}) {
  const [load, setLoad] = useState<Load>({ state: "loading" });
  const [attempt, setAttempt] = useState(0);
  const [hideWhitespace] = usePreference(HIDE_WHITESPACE, false);
  const [progress, setProgress] = useState<ReviewProgressSummary | null>(null);
  const [viewedFold, setViewedFold] = useState<ViewedFold | null>(null);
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

  const panel = useViewerPanel(active);
  const view = load.state === "ready" ? load.view : null;

  const onViewChangeRef = useRef(onViewChange);
  onViewChangeRef.current = onViewChange;
  useEffect(() => {
    onViewChangeRef.current?.(view);
  }, [view]);

  return (
    <div ref={panel.root} className="flex h-full flex-col">
      <ViewerToolbar
        view={view}
        progress={progress}
        active={active}
        sidebar={{
          open: panel.shown,
          label: panel.shown ? "Hide file tree (⌘⇧L)" : "Show file tree (⌘⇧L)",
          onToggle: panel.toggle,
        }}
        viewedFold={load.state === "ready" ? viewedFold : null}
      >
        {toolbarExtras}
      </ViewerToolbar>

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
        <Centered>{emptyMessage}</Centered>
      ) : (
        <LoadedDiff
          key={`${sourceKey}:${load.view.options.ignoreWhitespace}`}
          repositoryId={repositoryId}
          view={load.view}
          review={review && load.review ? { target: review, initial: load.review } : null}
          active={active}
          panel={panel}
          onProgress={setProgress}
          onViewedFold={setViewedFold}
          hunkActions={hunkActions}
          fileActions={fileActions}
          drafts={drafts}
          threads={threads}
          links={links}
          reveal={reveal}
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

/** The tree view lays out the stream model as it is. */
const asIs = (model: StreamModel) => model;

function LoadedDiff({
  repositoryId,
  view,
  review: reviewSource,
  active,
  panel,
  onProgress,
  onViewedFold,
  hunkActions,
  fileActions,
  drafts,
  threads,
  links,
  reveal,
}: {
  repositoryId: RepositoryId;
  view: DiffView;
  review: { target: ReviewTarget; initial: ReviewState } | null;
  active: boolean;
  panel: ViewerPanel;
  onProgress: (progress: ReviewProgressSummary | null) => void;
  onViewedFold: (fold: ViewedFold | null) => void;
  hunkActions?: RowContext["hunkActions"];
  fileActions?: RowContext["fileActions"];
  drafts?: DraftsSource;
  threads?: ThreadsSource;
  links?: CodeLinks;
  reveal: RevealRequest | null;
}) {
  const review = useReview(
    repositoryId,
    reviewSource?.target ?? null,
    view.files,
    reviewSource?.initial ?? null,
    view.commits.head,
  );
  const items = useMemo(
    (): StreamItems => ({ files: view.files, source: null, blocks: null }),
    [view],
  );
  const stream = useReviewStream({
    repositoryId,
    view,
    number: reviewSource?.target.number ?? null,
    review,
    active,
    items,
    arrange: asIs,
    hunkActions,
    fileActions,
    drafts,
    threads,
    onProgress,
    links,
    revealLine: reveal?.at ?? null,
    onLineRevealed: reveal?.onRevealed,
  });
  const { model, streamRef, context, focus, setFocus, walkVisits } = stream;
  useViewedFoldReport(stream.viewed, null, onViewedFold);
  const [activeFile, setActiveFile] = useState(0);

  const jumpToFile = useCallback(
    (file: number) => {
      setFocus({ file, hunk: null });
      streamRef.current?.scrollToFile(file);
    },
    [setFocus, streamRef],
  );

  // n/p: files (j/k and v are the shared stream's), the visited ones first: back to the file a
  // jump came from (where you were in it), forward again, then on in path order.
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.metaKey || event.ctrlKey || event.altKey || isEditable(event.target)) return;
      const handle = streamRef.current;
      if (!handle || (event.key !== "n" && event.key !== "p")) return;
      event.preventDefault();
      if (walkVisits(event.key === "n" ? 1 : -1, true)) return;
      const { fileRows, rows } = model;
      const fileEnd = (file: number) => (fileRows[file + 1] ?? rows.length) - 1;
      const focusedFile = focus?.file;
      const base =
        focusedFile !== undefined &&
        handle.isRangeVisible(fileRows[focusedFile], fileEnd(focusedFile))
          ? focusedFile
          : activeFile;
      // Files ⌘F leaves out have no rows: skip them.
      const empty = (file: number) => fileRows[file] > fileEnd(file);
      const step = event.key === "n" ? 1 : -1;
      let next = base + step;
      while (next >= 0 && next < fileRows.length && empty(next)) next += step;
      if (next >= 0 && next < fileRows.length) jumpToFile(next);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, model, focus, activeFile, jumpToFile, streamRef, walkVisits]);

  return (
    <div className="relative flex min-h-0 flex-1">
      {panel.shown && (
        <aside data-viewer-panel className={viewerPanelClass(panel)}>
          <div className="min-h-0 flex-1">
            <FileTree
              files={context.files}
              active={activeFile}
              applied={context.review?.fileStates ?? null}
              only={stream.finding}
              onSelect={(file) => {
                jumpToFile(file);
                panel.picked();
              }}
              onSetViewed={
                stream.review && view
                  ? (files, viewed) =>
                      stream.review?.setBlocksApplied(
                        files.flatMap((file) =>
                          (view.files[file]?.blocks ?? []).map((_, block) => ({ file, block })),
                        ),
                        viewed,
                      )
                  : undefined
              }
            />
          </div>
          <KeyHints second="files" stream={stream} />
        </aside>
      )}
      <div className="relative flex min-w-0 flex-1 flex-col">
        {stream.banners}
        <div className="min-h-0 flex-1" onContextMenu={stream.onContextMenu}>
          <DiffStream
            ref={streamRef}
            model={model}
            context={context}
            onActiveChange={setActiveFile}
            {...stream.streamProps}
          />
        </div>
        {stream.overlay}
      </div>
    </div>
  );
}

// The pieces both Changes views use, where they were first defined.
export { isEditable, usePeek } from "./ReviewStream";
export { ReviewMeter } from "./toolbarControls";
