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
 * Keyboard: `j`/`k` move between hunks, `n`/`p` between files.
 */
import clsx from "clsx";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  core,
  errorMessage,
  type DiffCommits,
  type DiffFile,
  type DiffLine,
  type DiffOptions,
  type DiffView,
  type RepositoryId,
} from "../../lib/core";
import { Button, IconButton, Kbd } from "../ui";
import "./diff.css";
import { DiffStream, type StreamHandle } from "./DiffStream";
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
import { FULL_FILES_BY_DEFAULT, usePreference } from "./preferences";
import { Counts, type ExpandDirection, type RowContext } from "./rows";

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
  | { state: "ready"; view: DiffView }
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
  hunkActions,
  fileActions,
}: {
  repositoryId: RepositoryId;
  source: DiffSource;
  /** Visible and receiving keyboard shortcuts. */
  active: boolean;
  /** Extra toolbar content, on its left (e.g. review progress). */
  toolbarExtras?: ReactNode;
  /** Told about each loaded view, and null while loading or after an error (e.g. tab counts). */
  onViewChange?: (view: DiffView | null) => void;
  hunkActions?: RowContext["hunkActions"];
  fileActions?: RowContext["fileActions"];
}) {
  const [load, setLoad] = useState<Load>({ state: "loading" });
  const [attempt, setAttempt] = useState(0);
  const [hideWhitespace, setHideWhitespace] = usePreference(HIDE_WHITESPACE, false);
  const sourceKey = JSON.stringify(source);

  useEffect(() => {
    let cancelled = false;
    setLoad({ state: "loading" });
    loadDiff(repositoryId, JSON.parse(sourceKey) as DiffSource, {
      ignoreWhitespace: hideWhitespace,
    }).then(
      (view) => !cancelled && setLoad({ state: "ready", view }),
      (error) => !cancelled && setLoad({ state: "error", message: errorMessage(error) }),
    );
    return () => {
      cancelled = true;
    };
  }, [repositoryId, sourceKey, hideWhitespace, attempt]);

  const [treeOpen, setTreeOpen] = usePreference("viewer.fileTreeOpen", true);
  const view = load.state === "ready" ? load.view : null;

  const onViewChangeRef = useRef(onViewChange);
  onViewChangeRef.current = onViewChange;
  useEffect(() => {
    onViewChangeRef.current?.(view);
  }, [view]);

  return (
    <div className="flex h-full flex-col">
      <div className="flex h-9 shrink-0 items-center gap-3 border-b border-separator px-4">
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
          active={active}
          treeOpen={treeOpen}
          hunkActions={hunkActions}
          fileActions={fileActions}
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

function LoadedDiff({
  repositoryId,
  view,
  active,
  treeOpen,
  hunkActions,
  fileActions,
}: {
  repositoryId: RepositoryId;
  view: DiffView;
  active: boolean;
  treeOpen: boolean;
  hunkActions?: RowContext["hunkActions"];
  fileActions?: RowContext["fileActions"];
}) {
  const [fullByDefault] = usePreference(FULL_FILES_BY_DEFAULT, false);
  const [states, setStates] = useState<Record<number, FileState>>({});
  const [activeFile, setActiveFile] = useState(0);
  const [focus, setFocus] = useState<{ file: number; hunk: number | null } | null>(null);
  const streamRef = useRef<StreamHandle>(null);
  const highlighter = useMemo(() => new Highlighter(), []);

  // Latest values for callbacks that must stay stable (rows are memoized on them).
  const latest = useRef({ view, states, fullByDefault });
  latest.current = { view, states, fullByDefault };
  const inFlight = useRef(new Set<number>());

  const files = useMemo(
    () => view.files.map((file, index) => shownFile(file, states[index])),
    [view, states],
  );
  const model = useMemo(
    () => buildModel(view.files, states, fullByDefault),
    [view, states, fullByDefault],
  );
  const languages = useMemo(() => view.files.map((file) => languageOf(file.path)), [view]);
  const fullFile = useMemo(
    () => files.map((file, index) => isFullFile(file, states[index], fullByDefault)),
    [files, states, fullByDefault],
  );

  const update = useCallback(
    (file: number, change: (state: FileState) => FileState) =>
      setStates((current) => ({ ...current, [file]: change(current[file] ?? {}) })),
    [],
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

  const onShowNoise = useCallback(
    (fileIndex: number, show: boolean) => {
      const { view, states } = latest.current;
      if (!show || states[fileIndex]?.loaded) {
        update(fileIndex, (state) => ({ ...state, showNoise: show }));
        return;
      }
      const path = view.files[fileIndex].path;
      void read(
        fileIndex,
        () => core.diffFile(repositoryId, view.commits, path, view.options),
        (state, loaded: DiffFile) => ({ ...state, loaded, showNoise: true }),
      );
    },
    [read, update, repositoryId],
  );

  const onToggleCollapsed = useCallback(
    (file: number) => update(file, (state) => ({ ...state, collapsed: !state.collapsed })),
    [update],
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

  const context: RowContext = useMemo(
    () => ({
      files,
      states,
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
      hunkActions,
      fileActions,
    }),
    [
      files,
      states,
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
      hunkActions,
      fileActions,
    ],
  );

  const jumpToFile = useCallback(
    (file: number) => {
      setFocus({ file, hunk: null });
      streamRef.current?.scrollToFile(model.fileRows[file]);
    },
    [model],
  );

  // j/k: hunks (and files shown as a single item); n/p: files.
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.metaKey || event.ctrlKey || event.altKey || isEditable(event.target)) return;
      const stream = streamRef.current;
      if (!stream || !["j", "k", "n", "p"].includes(event.key)) return;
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
  }, [active, model, focus, activeFile, jumpToFile]);

  return (
    <div className="flex min-h-0 flex-1">
      {treeOpen && (
        <aside className="flex w-72 shrink-0 flex-col border-r border-separator bg-sidebar/60">
          <div className="min-h-0 flex-1">
            <FileTree files={files} active={activeFile} onSelect={jumpToFile} />
          </div>
          <p className="flex flex-wrap items-center gap-1 border-t border-separator px-3 py-2 text-xs text-subtle">
            <Kbd>j</Kbd>
            <Kbd>k</Kbd> hunks <span className="mx-1" /> <Kbd>n</Kbd>
            <Kbd>p</Kbd> files
          </p>
        </aside>
      )}
      <div className="min-w-0 flex-1">
        <DiffStream
          ref={streamRef}
          model={model}
          context={context}
          onActiveFileChange={setActiveFile}
        />
      </div>
    </div>
  );
}

function isEditable(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
  );
}
