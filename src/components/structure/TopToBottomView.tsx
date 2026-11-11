/**
 * The top-to-bottom view of a followed PR (spec: user stories 92, 93, 103, 106, 107; ticket 21):
 * its changes grouped by layer, then module, then file, read from foundations to entry points
 * (or the other way round), with sticky layer headers. Built offline by the core's structure
 * engine; no LLM.
 *
 * It reuses the diff viewer's pieces: its rows (file headers, hunk headers with the eye, lines,
 * applied rendering), its stream model, its applied-state hook and ⌥ peek, so applying here is
 * the same state as in the tree view (both write block identities to the core). Each file shows
 * only the display hunks holding the blocks of its nodes in that layer (see `model.ts`).
 *
 * Keyboard, in reading order: `j`/`k` hunks, `n`/`p` files, `v` applies the current hunk and moves
 * to the next unapplied one, `⌥` (held) peeks.
 *
 * The left sidebar lists the layers with their progress; the depth rail (ticket 25) replaces it.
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
  type DiffView,
  type FollowedPr,
  type PrStructure,
  type ReadingDirection,
  type RepositoryId,
  type ReviewState,
  type StructureLayer,
} from "../../lib/core";
import { useNoiseVersion } from "../../lib/noiseVersion";
import { HIDE_WHITESPACE, ReviewMeter, isEditable, usePeek } from "../diff/DiffViewer";
import { useAppliedCollapse } from "../diff/appliedCollapse";
import "../diff/diff.css";
import { Highlighter, languageOf } from "../diff/highlight";
import { TreeIcon } from "../diff/icons";
import {
  EXPAND_STEP,
  buildModel,
  isFullFile,
  revealed,
  shownFile,
  type FileState,
  type Stop,
} from "../diff/model";
import { FULL_FILES_BY_DEFAULT, usePreference } from "../diff/preferences";
import {
  fileProgress,
  reviewProgress,
  stateOf,
  useReview,
  type AppliedFlags,
  type Progress,
  type ReviewProgressSummary,
} from "../diff/review";
import { Counts, type ExpandDirection, type RowContext, type RowReview } from "../diff/rows";
import { Button, IconButton, Kbd } from "../ui";
import {
  LAYER_ROW_HEIGHT,
  MODULE_ROW_HEIGHT,
  buildSections,
  layoutStream,
  type Section,
} from "./model";
import { useReadingDirection } from "./preferences";
import { Segmented } from "./Segmented";
import { StructureStream, type StructureStreamHandle } from "./StructureStream";

const DIRECTIONS = [
  {
    value: "dependencies_first",
    label: "Dependencies first",
    title: "Foundations first: what's used before what uses it",
  },
  {
    value: "entry_points_first",
    label: "Entry points first",
    title: "What the PR does first, then how it does it",
  },
] as const satisfies readonly { value: ReadingDirection; label: string; title: string }[];

type Load =
  | { state: "loading" }
  | { state: "ready"; view: DiffView; built: PrStructure; review: ReviewState }
  | { state: "error"; message: string };

function sameRevision(a: DiffCommits, b: DiffCommits): boolean {
  return a.head === b.head && a.base === b.base && a.mergeBase === b.mergeBase;
}

export function TopToBottomView({
  pr,
  active,
  toggle,
  onViewChange,
}: {
  pr: FollowedPr;
  /** Visible and receiving keyboard shortcuts. */
  active: boolean;
  /** The Tree / Top to bottom toggle, for the toolbar. */
  toggle: ReactNode;
  onViewChange?: (view: DiffView | null) => void;
}) {
  const { repositoryId, number } = pr;
  const pinned = pr.pinnedRevision;
  const commitsKey = JSON.stringify({
    head: pinned.headOid,
    base: pinned.baseOid,
    mergeBase: pinned.mergeBaseOid,
  } satisfies DiffCommits);
  const [load, setLoad] = useState<Load>({ state: "loading" });
  const [attempt, setAttempt] = useState(0);
  const [hideWhitespace, setHideWhitespace] = usePreference(HIDE_WHITESPACE, false);
  const [direction, setDirection] = useReadingDirection();
  // The depth rail replaces the file tree, so one toggle shows either.
  const [sidebarOpen, setSidebarOpen] = usePreference("viewer.fileTreeOpen", true);
  const [progress, setProgress] = useState<ReviewProgressSummary | null>(null);
  const noiseVersion = useNoiseVersion(repositoryId);

  useEffect(() => {
    let cancelled = false;
    setLoad({ state: "loading" });
    setProgress(null);
    // The diff first: the structure and the review state are built on the same (cached) diff.
    core
      .diffRevision(repositoryId, JSON.parse(commitsKey) as DiffCommits, {
        ignoreWhitespace: hideWhitespace,
      })
      .then(async (view) => {
        const [built, review] = await Promise.all([
          core.prStructure(repositoryId, number, direction),
          core.reviewState(repositoryId, number),
        ]);
        return { view, built, review };
      })
      .then(
        ({ view, built, review }) => {
          if (cancelled) return;
          if (!sameRevision(view.commits, built.commits)) {
            setLoad({
              state: "error",
              message: "The PR moved to another revision while it was being laid out.",
            });
          } else {
            setLoad({ state: "ready", view, built, review });
          }
        },
        (error) => !cancelled && setLoad({ state: "error", message: errorMessage(error) }),
      );
    return () => {
      cancelled = true;
    };
  }, [repositoryId, number, commitsKey, hideWhitespace, direction, attempt, noiseVersion]);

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
        {toggle}
        <Segmented
          label="Reading direction"
          value={direction}
          options={DIRECTIONS}
          onChange={setDirection}
        />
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
            label={sidebarOpen ? "Hide layers" : "Show layers"}
            onClick={() => setSidebarOpen(!sidebarOpen)}
            className={clsx(sidebarOpen && "text-fg")}
          >
            <TreeIcon />
          </IconButton>
        </div>
      </div>

      {load.state === "loading" ? (
        <Centered>Laying out the changes by layer…</Centered>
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
        <LoadedStructure
          key={`${commitsKey}:${load.view.options.ignoreWhitespace}:${direction}`}
          repositoryId={repositoryId}
          number={number}
          view={load.view}
          built={load.built}
          initialReview={load.review}
          active={active}
          sidebarOpen={sidebarOpen}
          onProgress={setProgress}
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

/** `flags` with `blocks` of one file applied, to look ahead before the state updates. */
function withApplied(flags: AppliedFlags, file: number, blocks: readonly number[]): AppliedFlags {
  const next = [...flags];
  next[file] = [...flags[file]];
  for (const block of blocks) next[file][block] = true;
  return next;
}

function addProgress(into: Progress, more: Progress) {
  into.applied += more.applied;
  into.total += more.total;
}

function LoadedStructure({
  repositoryId,
  number,
  view,
  built,
  initialReview,
  active,
  sidebarOpen,
  onProgress,
}: {
  repositoryId: RepositoryId;
  number: number;
  view: DiffView;
  built: PrStructure;
  initialReview: ReviewState;
  active: boolean;
  sidebarOpen: boolean;
  onProgress: (progress: ReviewProgressSummary | null) => void;
}) {
  const layers = built.structure.layers;
  const sections = useMemo(() => buildSections(view, built), [view, built]);
  const [fullByDefault] = usePreference(FULL_FILES_BY_DEFAULT, false);
  /** Per section. */
  const [states, setStates] = useState<Record<number, FileState>>({});
  const [activeSection, setActiveSection] = useState(0);
  /** `file` is a section index. */
  const [focus, setFocus] = useState<{ file: number; hunk: number | null } | null>(null);
  const [scrollTarget, setScrollTarget] = useState<{ file: number; hunk: number | null } | null>(
    null,
  );
  const streamRef = useRef<StructureStreamHandle>(null);
  const highlighter = useMemo(() => new Highlighter(), []);

  // Applied state is per file of the view (shared with the tree view through the core); each
  // section reads its file's flags.
  const target = useMemo(() => ({ number }), [number]);
  const review = useReview(repositoryId, target, view.files, initialReview, view.commits.head);
  const peek = usePeek(active && review !== null);
  const flags = review?.flags ?? null;
  const anyApplied = useMemo(() => !!flags?.some((file) => file.some(Boolean)), [flags]);
  const sectionFlags = useMemo(
    () => (flags ? sections.map((section) => flags[section.file]) : null),
    [flags, sections],
  );

  const latest = useRef({ view, sections, states, fullByDefault, review });
  latest.current = { view, sections, states, fullByDefault, review };
  const inFlight = useRef(new Set<number>());

  const update = useCallback(
    (section: number, change: (state: FileState) => FileState) =>
      setStates((current) => ({ ...current, [section]: change(current[section] ?? {}) })),
    [],
  );

  // Fully applied sections collapse to their header, as in the tree view (`appliedCollapse.ts`).
  // A section of a file split across layers collapses once *its* hunks are applied, so the
  // collapse looks at just the blocks the section shows (single-item files: all of them).
  const collapseFlags = useMemo(
    () =>
      sectionFlags
        ? sections.map((section, index) => {
            const file = sectionFlags[index] ?? [];
            const blocks = new Set(section.shown.hunks.flatMap((hunk) => hunk.blocks));
            return blocks.size === 0 ? file : [...blocks].sort((a, b) => a - b).map((b) => !!file[b]);
          })
        : null,
    [sectionFlags, sections],
  );
  const collapse = useAppliedCollapse(collapseFlags, states, update);
  const shownStates = collapse.states;

  const files = useMemo(
    () => sections.map((section, index) => shownFile(section.shown, shownStates[index])),
    [sections, shownStates],
  );
  const model = useMemo(() => {
    const stream = buildModel(
      sections.map((section) => section.shown),
      shownStates,
      fullByDefault,
      sectionFlags ? { flags: sectionFlags, peek: peek && anyApplied } : null,
    );
    return layoutStream(sections, layers, stream);
  }, [sections, layers, shownStates, fullByDefault, sectionFlags, peek, anyApplied]);
  const languages = useMemo(() => sections.map((section) => languageOf(section.path)), [sections]);
  const fullFile = useMemo(
    () => files.map((file, index) => isFullFile(file, shownStates[index], fullByDefault)),
    [files, shownStates, fullByDefault],
  );


  /** Run one read for a section, flagging it busy and recording a failure on it. */
  const read = useCallback(
    async <T,>(
      section: number,
      run: () => Promise<T>,
      apply: (state: FileState, value: T) => FileState,
    ) => {
      if (inFlight.current.has(section)) return;
      inFlight.current.add(section);
      update(section, (state) => ({ ...state, busy: true, error: undefined }));
      try {
        const value = await run();
        update(section, (state) => ({ ...apply(state, value), busy: false }));
      } catch (error) {
        update(section, (state) => ({ ...state, busy: false, error: errorMessage(error) }));
      } finally {
        inFlight.current.delete(section);
      }
    },
    [update],
  );

  const withLines = (state: FileState, lines: DiffLine[]): Map<number, DiffLine> => {
    const context = new Map(state.context);
    for (const line of lines) if (line.newLine !== null) context.set(line.newLine, line);
    return context;
  };

  // Context and full files: only complete sections list gaps (see `model.ts`).
  const onNeedFullFile = useCallback(
    (index: number) => {
      const { view, sections, states } = latest.current;
      const state = states[index];
      const file = shownFile(sections[index].shown, state);
      if (state?.fullLoaded || state?.error || !file.newPath || file.gaps.length === 0) return;
      const request = { commit: view.commits.head, path: file.newPath, gaps: file.gaps };
      void read(
        index,
        () => core.diffFullFile(repositoryId, request),
        (state, gaps) => ({ ...state, context: withLines(state, gaps.flat()), fullLoaded: true }),
      );
    },
    [read, repositoryId],
  );

  const onExpand = useCallback(
    (index: number, gapIndex: number, direction: ExpandDirection) => {
      const { view, sections, states } = latest.current;
      const state = states[index];
      const file = shownFile(sections[index].shown, state);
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
        update(index, reveal);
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
        index,
        () => core.diffContext(repositoryId, request),
        (state, lines) => reveal({ ...state, context: withLines(state, lines) }),
      );
    },
    [read, update, repositoryId],
  );

  const onShowNoise = useCallback(
    (index: number, show: boolean) => {
      const { view, sections, states } = latest.current;
      if (!show || states[index]?.loaded) {
        update(index, (state) => ({ ...state, showNoise: show }));
        return;
      }
      const path = view.files[sections[index].file].path;
      void read(
        index,
        () => core.diffFile(repositoryId, view.commits, path, view.options),
        (state, loaded: DiffFile) => ({ ...state, loaded, showNoise: true }),
      );
    },
    [read, update, repositoryId],
  );

  // Expanding a collapsed section (fully applied, or collapsed by hand) lands on its header.
  const shownStatesRef = useRef(shownStates);
  shownStatesRef.current = shownStates;
  const { toggleCollapsed } = collapse;
  const onToggleCollapsed = useCallback(
    (index: number) => {
      if (shownStatesRef.current[index]?.collapsed) setScrollTarget({ file: index, hunk: null });
      toggleCollapsed(index);
    },
    [toggleCollapsed],
  );

  const onToggleFullFile = useCallback(
    (index: number) => {
      const { sections, fullByDefault } = latest.current;
      update(index, (state) => ({
        ...state,
        fullFile: !isFullFile(shownFile(sections[index].shown, state), state, fullByDefault),
        error: undefined,
      }));
    },
    [update],
  );

  const onFocus = useCallback((file: number, hunk: number | null) => setFocus({ file, hunk }), []);

  /** The blocks of a display hunk of a section, or (with `hunk` null) all of the section's. */
  const blocksOf = useCallback((index: number, hunk: number | null): readonly number[] => {
    const { sections, states } = latest.current;
    const section = sections[index];
    if (hunk === null) return section.blocks;
    return shownFile(section.shown, states[index]).hunks[hunk]?.blocks ?? [];
  }, []);

  /** Clicking an eye: applies the hunk or section unless it's fully applied, then un-applies. */
  const onToggleApplied = useCallback(
    (index: number, hunk: number | null) => {
      const { review, sections } = latest.current;
      if (!review) return;
      const file = sections[index].file;
      const blocks = blocksOf(index, hunk);
      review.setApplied(file, blocks, stateOf(review.flags[file], blocks) !== "applied");
    },
    [blocksOf],
  );

  const fileStates = useMemo(
    () =>
      flags ? sections.map((section) => stateOf(flags[section.file], section.blocks)) : null,
    [flags, sections],
  );
  const progress = useMemo(
    () =>
      flags
        ? sections.map((section) => fileProgress(section.shown, flags[section.file]))
        : null,
    [flags, sections],
  );
  const rowReview: RowReview | null = useMemo(
    () =>
      sectionFlags && fileStates && progress
        ? { flags: sectionFlags, fileStates, progress, onToggle: onToggleApplied }
        : null,
    [sectionFlags, fileStates, progress, onToggleApplied],
  );

  // The PR's progress, for the toolbar: the same as the tree view's.
  useLayoutEffect(() => {
    onProgress(flags ? reviewProgress(view.files, flags) : null);
  }, [view, flags, onProgress]);

  // Per layer: hunks applied of total, and its files.
  const layerProgress = useMemo(() => {
    const totals = layers.map(() => ({ hunks: { applied: 0, total: 0 }, files: 0 }));
    sections.forEach((section, index) => {
      const entry = totals[section.layer];
      entry.files++;
      if (progress) addProgress(entry.hunks, progress[index]);
    });
    return totals;
  }, [layers, sections, progress]);

  const jumpToFile = useCallback((index: number) => {
    setFocus({ file: index, hunk: null });
    streamRef.current?.scrollToFile(index);
  }, []);

  const jumpToLayer = useCallback(
    (layer: number) => {
      const first = sections.findIndex((section) => section.layer === layer);
      if (first >= 0) setFocus({ file: first, hunk: null });
      streamRef.current?.scrollToLayer(layer);
    },
    [sections],
  );

  // "Also in Layer N": the same file's section in that layer.
  const fileActions = useCallback(
    (_file: DiffFile, index: number): ReactNode => {
      const section = sections[index];
      if (!section || section.alsoIn.length === 0) return null;
      return section.alsoIn.map((ref) => {
        const target = sections.findIndex(
          (other) => other.file === section.file && layers[other.layer]?.number === ref.number,
        );
        return (
          <button
            key={ref.number}
            type="button"
            disabled={target < 0}
            title={`This file also has changes in Layer ${ref.number} · ${ref.name}`}
            className="h-6 rounded px-2 text-xs font-medium text-accent hover:bg-accent/10 disabled:text-subtle"
            onClick={(event) => {
              event.stopPropagation();
              if (target >= 0) jumpToFile(target);
            }}
          >
            Also in Layer {ref.number}
          </button>
        );
      });
    },
    [sections, layers, jumpToFile],
  );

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
      fileActions,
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
      fileActions,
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

  // j/k: hunks (and files shown as a single item); n/p: files; v: apply and move on. All in
  // reading order.
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.metaKey || event.ctrlKey || event.altKey || isEditable(event.target)) return;
      const stream = streamRef.current;
      const keys = flags ? ["j", "k", "n", "p", "v"] : ["j", "k", "n", "p"];
      if (!stream || !keys.includes(event.key)) return;
      event.preventDefault();
      const { stops, fileRows, sectionEnds, rows } = model;
      const index = focus
        ? stops.findIndex((stop) => stop.file === focus.file && stop.hunk === focus.hunk)
        : -1;
      const current = stops[index] as Stop | undefined;
      // Keys move on from the focus while any of it is in view, otherwise from what's in view.
      const visible =
        current !== undefined &&
        stream.isRangeVisible(
          current.row,
          Math.min(stops[index + 1]?.row ?? rows.length, sectionEnds[current.file]) - 1,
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
        if (target.hunk === null) stream.scrollToFile(target.file);
        else stream.scrollToRow(target.row);
      } else if (event.key === "v") {
        if (!flags) return;
        const { sections } = latest.current;
        // The current hunk: the focus while it's in view, else the one at the top of the view
        // (or the next one, between files).
        let at = current && visible ? index : -1;
        if (at < 0) {
          const top = stream.topRow();
          const above = stops.findLastIndex((stop) => stop.row <= top);
          at =
            above >= 0 && top < sectionEnds[stops[above].file]
              ? above
              : stops.findIndex((stop) => stop.row >= top);
        }
        const target = stops[at];
        if (!target) return;
        // A hunk without blocks of its section has nothing to apply: never stop on it.
        const stateIn = (flags: AppliedFlags, stop: Stop): AppliedState => {
          const blocks = blocksOf(stop.file, stop.hunk);
          return blocks.length === 0 ? "applied" : stateOf(flags[sections[stop.file].file], blocks);
        };
        const blocks = blocksOf(target.file, target.hunk);
        if (stateIn(flags, target) !== "applied") onToggleApplied(target.file, target.hunk);
        // The next unapplied hunk after it, wrapping around; judged with the hunk applied.
        const after = withApplied(flags, sections[target.file].file, blocks);
        let next: Stop | undefined;
        for (let step = 1; step < stops.length && !next; step++) {
          const stop = stops[(at + step) % stops.length];
          if (stateIn(after, stop) !== "applied") next = stop;
        }
        const goal = next ?? target;
        setFocus({ file: goal.file, hunk: goal.hunk });
        if (next) setScrollTarget({ file: next.file, hunk: next.hunk });
      } else {
        const focused = focus?.file;
        const base =
          focused !== undefined &&
          stream.isRangeVisible(fileRows[focused], sectionEnds[focused] - 1)
            ? focused
            : activeSection;
        const next = event.key === "n" ? base + 1 : base - 1;
        if (next >= 0 && next < fileRows.length) jumpToFile(next);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, model, focus, activeSection, jumpToFile, flags, blocksOf, onToggleApplied]);

  const activeLayer = sections[activeSection]?.layer ?? 0;

  const renderLayer = useCallback(
    (layer: number, pinned: boolean) => (
      <LayerHeader
        layer={layers[layer]}
        total={layers.length}
        files={layerProgress[layer]?.files ?? 0}
        hunks={progress ? layerProgress[layer]?.hunks : undefined}
        pinned={pinned}
      />
    ),
    [layers, layerProgress, progress],
  );
  const renderModule = useCallback(
    (layer: number, module: number) => (
      <ModuleHeader name={layers[layer]?.modules[module]?.name ?? ""} />
    ),
    [layers],
  );

  return (
    <div className="flex min-h-0 flex-1">
      {sidebarOpen && (
        // The depth rail (ticket 25) takes this place.
        <aside className="flex w-72 shrink-0 flex-col border-r border-separator bg-sidebar/60">
          <div className="min-h-0 flex-1 overflow-y-auto py-2">
            <LayerList
              layers={layers}
              sections={sections}
              progress={layerProgress}
              activeLayer={activeLayer}
              activeSection={activeSection}
              onSelectLayer={jumpToLayer}
              onSelectSection={jumpToFile}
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
          </p>
        </aside>
      )}
      <div className="flex min-w-0 flex-1 flex-col">
        {review?.error && (
          <div className="flex shrink-0 items-center gap-2 border-b border-separator bg-danger/10 px-4 py-1.5 text-sm text-danger">
            <span className="selectable min-w-0 flex-1">
              Couldn't update the applied state, so it was reloaded: {review.error}
            </span>
            <Button onClick={review.dismissError}>Dismiss</Button>
          </div>
        )}
        <div className="min-h-0 flex-1">
          <StructureStream
            ref={streamRef}
            model={model}
            context={context}
            renderLayer={renderLayer}
            renderModule={renderModule}
            onActiveSectionChange={setActiveSection}
          />
        </div>
      </div>
    </div>
  );
}

function layerTitle(layer: StructureLayer): string | undefined {
  return layer.placement.type === "graph_depth"
    ? "Files that match no layer rule, placed by their depth in the dependency graph"
    : undefined;
}

/** "Layer 2/4 · application", its files and hunks applied; pinned while its files scroll by. */
function LayerHeader({
  layer,
  total,
  files,
  hunks,
  pinned,
}: {
  layer: StructureLayer | undefined;
  total: number;
  files: number;
  hunks: Progress | undefined;
  pinned: boolean;
}) {
  if (!layer) return null;
  const done = !!hunks && hunks.total > 0 && hunks.applied === hunks.total;
  return (
    <div className="bg-window px-4 pt-2" style={{ height: LAYER_ROW_HEIGHT }}>
      <div
        className={clsx(
          "flex h-8 items-center gap-2 rounded-md border border-accent/25 bg-accent/[0.08] px-3",
          pinned && "shadow-[0_2px_4px_rgb(0_0_0/0.06)]",
        )}
        title={layerTitle(layer)}
      >
        <span className="shrink-0 text-xs font-semibold tabular-nums text-accent">
          Layer {layer.number}/{total}
        </span>
        <span className="text-subtle">·</span>
        <span className="min-w-0 truncate text-sm font-semibold">{layer.name}</span>
        <span className="ml-auto flex shrink-0 items-center gap-2 text-xs tabular-nums text-muted">
          <span>
            {files} {files === 1 ? "file" : "files"}
          </span>
          {hunks && (
            <span className={clsx(done && "text-success")}>
              {hunks.applied}/{hunks.total} hunks
            </span>
          )}
        </span>
      </div>
    </div>
  );
}

function ModuleHeader({ name }: { name: string }) {
  return (
    <div className="flex items-end px-5 pb-1" style={{ height: MODULE_ROW_HEIGHT }}>
      <span className="truncate font-mono text-xs font-medium text-muted">{name}</span>
    </div>
  );
}

/** The sidebar: layers in reading order with their progress, and their files. */
function LayerList({
  layers,
  sections,
  progress,
  activeLayer,
  activeSection,
  onSelectLayer,
  onSelectSection,
}: {
  layers: StructureLayer[];
  sections: Section[];
  progress: { hunks: Progress; files: number }[];
  activeLayer: number;
  activeSection: number;
  onSelectLayer: (layer: number) => void;
  onSelectSection: (section: number) => void;
}) {
  return (
    <nav aria-label="Layers" className="flex flex-col gap-1 px-2">
      {layers.map((layer, layerIndex) => {
        const { hunks, files } = progress[layerIndex] ?? { hunks: { applied: 0, total: 0 }, files: 0 };
        if (files === 0) return null;
        const done = hunks.total > 0 && hunks.applied === hunks.total;
        return (
          <div key={layerIndex}>
            <button
              type="button"
              title={layerTitle(layer)}
              className={clsx(
                "flex w-full flex-col gap-1 rounded-md px-2 py-1.5 text-left",
                layerIndex === activeLayer ? "bg-accent/10" : "hover:bg-fg/[0.05]",
              )}
              onClick={() => onSelectLayer(layerIndex)}
            >
              <span className="flex w-full items-center gap-2">
                <span className="w-4 shrink-0 text-right text-xs font-semibold tabular-nums text-accent">
                  {layer.number}
                </span>
                <span className="min-w-0 flex-1 truncate text-sm font-medium">{layer.name}</span>
                <span
                  className={clsx(
                    "shrink-0 text-xs tabular-nums",
                    done ? "text-success" : "text-subtle",
                  )}
                  title={`${hunks.applied} of ${hunks.total} hunks applied · ${files} ${files === 1 ? "file" : "files"}`}
                >
                  {hunks.applied}/{hunks.total}
                </span>
              </span>
              <span className="ml-6 h-1 overflow-hidden rounded-full bg-fg/10">
                <span
                  className={clsx(
                    "block h-full rounded-full transition-[width] duration-200",
                    done ? "bg-success" : "bg-accent/70",
                  )}
                  style={{ width: `${hunks.total ? (hunks.applied / hunks.total) * 100 : 0}%` }}
                />
              </span>
            </button>
            <ul className="ml-6 mt-0.5">
              {sections.map((section, index) =>
                section.layer === layerIndex ? (
                  <li key={index}>
                    <button
                      type="button"
                      title={section.path}
                      className={clsx(
                        "w-full truncate rounded px-2 py-0.5 text-left font-mono text-xs",
                        index === activeSection
                          ? "bg-fg/[0.07] text-fg"
                          : "text-muted hover:bg-fg/[0.05] hover:text-fg",
                      )}
                      onClick={() => onSelectSection(index)}
                    >
                      {section.path.split("/").pop()}
                    </button>
                  </li>
                ) : null,
              )}
            </ul>
          </div>
        );
      })}
    </nav>
  );
}
