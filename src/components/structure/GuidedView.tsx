/**
 * The Guided view of a followed PR (spec: user stories 147–160): the PR as the structure
 * engine's flow, in sections (intro, new concepts, threads, adoption groups, removals,
 * compositions, resources, file-level changes, tests, noise), each grouped into modules, files
 * and nodes (changed symbols), with sticky section headers and a breadcrumb of the node in view.
 * Built offline by the core's structure engine from the dependency graph alone; no LLM.
 *
 * It is the tree view's viewer with another order: the same stream (`DiffStream`), rows and
 * review hook (`../diff/ReviewStream.tsx`), so everything the tree view does works here too
 * (applying, peeking, reopened blocks, threads, drafts and the comment box, open in editor, the
 * sticky hunk header, lines left). Its items are **cards**: each shows only the display hunks
 * holding the blocks of its nodes, grouped under node labels (see `model.ts`); section and module
 * headers and node labels are rows of its own between them.
 *
 * Sections collapse like files: a chevron on the header, and a fully applied section starts (and
 * ends up) collapsed. The eye on a section header applies or un-applies every change in it.
 *
 * Keyboard, in reading order: `j`/`k` hunks, `n`/`p` nodes, `v` applies the current hunk and moves
 * to the next unapplied one, `⌥` (held) peeks, `c` comments, `o` opens in the editor. `j`/`k`
 * walk back through where you went first (after `v`, a node or an outline row, back to where you
 * came from) and forward again, then move on in reading order (`../diff/visits.ts`).
 *
 * The outline (`Outline.tsx`) takes the file tree's place on the left.
 *
 * **Ordering runs** (tickets 26–29, `../ordering/`): nothing runs on its own. Generate in the
 * toolbar shows the estimate, then runs on Run. With an ordering, the summary card opens the
 * stream, explanations sit under their node's label (dismissible) and look-closely flags show on
 * labels and outline rows. The run annotates the flow; it never reorders it. An ordering made
 * for another revision shows with a stale banner and Regenerate.
 */
import { useViewerPanel, viewerPanelClass, type ViewerPanel } from "../diff/viewerPanel";
import { CrossReferenceIcon, SortAscIcon, SortDescIcon } from "@primer/octicons-react";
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
  type AppliedState,
  type DiffCommits,
  type DiffFile,
  type DiffView,
  type FollowUp,
  type FollowedPr,
  type OrderingNode,
  type PrStructure,
  type ReadingDirection,
  type RepositoryId,
  type ReviewState,
} from "../../lib/core";
import { useNoiseVersion } from "../../lib/noiseVersion";
import { useAppliedCollapse } from "../diff/appliedCollapse";
import "../diff/diff.css";
import { DiffStream, type HostRow } from "../diff/DiffStream";
import type { FileState, Row, StreamModel } from "../diff/model";
import { ONE_HUNK_AT_A_TIME, usePreference } from "../diff/preferences";
import { codeLinksOf, type CodeLinks } from "../diff/codeLinks";
import { ToolbarIconButton } from "../diff/toolbarControls";
import {
  HIDE_WHITESPACE,
  KeyHints,
  ViewerToolbar,
  isEditable,
  useReviewStream,
  useViewedFoldReport,
  type ViewedFold,
  type StreamItems,
  type RevealRequest,
} from "../diff/ReviewStream";
import {
  useReview,
  type BlockAt,
  type Progress,
  type ReviewProgressSummary,
} from "../diff/review";
import type { DraftsSource } from "../drafts/useComments";
import { revisionLabel } from "../ordering/format";
import { GenerateButton, useGenerate } from "../ordering/Generate";
import { useLlmKeySet } from "../llm/keyState";
import { Spinner } from "../ordering/notes";
import {
  dismissRunError,
  useOrdering,
  useOrderingRun,
} from "../ordering/store";
import {
  NodeNotes,
  SummaryCard,
  nodeHasNotes,
  summaryHasContent,
  type OrderingOverlay,
} from "../ordering/StreamNotes";
import { useOffline } from "../publish/online";
import type { ThreadsSource } from "../threads/useThreads";
import { AnchoredPopover } from "../popover";
import { Button } from "../ui";
import { Outline, type RailNote } from "./Outline";
import {
  ModuleHeader,
  SectionHeader,
  NodeLabel,
  type NodeFacts,
  type NodeLlm,
  type NodeLlmAction,
} from "./headers";
import {
  MODULE_ROW_HEIGHT,
  NODE_ROW_HEIGHT,
  SECTION_ROW_HEIGHT,
  OVERLAY_ROW_ESTIMATE,
  buildStream,
  layoutStream,
  nodeAt,
  toCardHunk,
  toStreamHunk,
  type Card,
  type StreamOverlayRows,
  type StructureModel,
  type StructureRow,
} from "./model";
import { cycleMates, nodeName } from "./nodes";
import { useReadingDirection } from "./preferences";

/**
 * Reading direction, one button that flips it: dependencies first reads each thread upwards
 * from its foundations, entry points first downwards from where it starts.
 */
const DIRECTIONS: Record<
  ReadingDirection,
  { label: string; title: string; icon: ReactNode; other: ReadingDirection }
> = {
  dependencies_first: {
    label: "Dependencies first",
    title: "Foundations first: what's used before what uses it",
    icon: <SortAscIcon size={14} />,
    other: "entry_points_first",
  },
  entry_points_first: {
    label: "Entry points first",
    title: "What the PR does first, then how it does it",
    icon: <SortDescIcon size={14} />,
    other: "dependencies_first",
  },
};

function DirectionToggle({
  direction,
  onChange,
}: {
  direction: ReadingDirection;
  onChange: (direction: ReadingDirection) => void;
}) {
  const current = DIRECTIONS[direction];
  return (
    <ToolbarIconButton
      label={`Reading direction: ${current.label}`}
      title={`${current.label} (s)`}
      onClick={() => onChange(current.other)}
    >
      {current.icon}
    </ToolbarIconButton>
  );
}

type Load =
  | { state: "loading" }
  | { state: "ready"; view: DiffView; built: PrStructure; review: ReviewState }
  | { state: "error"; message: string };

function sameRevision(a: DiffCommits, b: DiffCommits): boolean {
  return a.head === b.head && a.base === b.base && a.mergeBase === b.mergeBase;
}

export function GuidedView({
  pr,
  repositoryName,
  active,
  toolbarExtras,
  onViewChange,
  drafts,
  threads,
  reveal = null,
}: {
  pr: FollowedPr;
  /** `owner/name`, for the PR's LLM cost in the Regenerate dropdown; null while unknown. */
  repositoryName: string | null;
  /** Visible and receiving keyboard shortcuts. */
  active: boolean;
  /** The host's toolbar controls (the view switch), on the right before the view's own. */
  toolbarExtras?: ReactNode;
  onViewChange?: (view: DiffView | null) => void;
  /** The review's drafts: commenting, and drafts shown inline. */
  drafts?: DraftsSource;
  /** The PR's review threads, placed on the revision shown. */
  threads?: ThreadsSource;
  /** A place to show (⌘O's Jump to change). */
  reveal?: RevealRequest | null;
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
  const [hideWhitespace] = usePreference(HIDE_WHITESPACE, false);
  const [direction, setDirection] = useReadingDirection();
  // The depth rail replaces the file tree, so one toggle shows either.
  const panel = useViewerPanel(active);
  const [progress, setProgress] = useState<ReviewProgressSummary | null>(null);
  const [viewedFold, setViewedFold] = useState<ViewedFold | null>(null);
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

  // ── The ordering run (tickets 26–29): nothing here runs on its own ─────────────────────────
  const offline = useOffline();
  const keySet = useLlmKeySet();
  const { load: orderingLoad, update: updateOrdering, reload: reloadOrdering } = useOrdering(
    repositoryId,
    number,
    commitsKey,
    noiseVersion,
  );
  const ordering = orderingLoad.state === "ready" ? orderingLoad.ordering : null;
  const runState = useOrderingRun(repositoryId, number);
  const generate = useGenerate({
    repositoryId,
    repositoryName,
    number,
    lastRun: ordering?.run ?? null,
    ready: load.state === "ready" && load.view.files.length > 0,
    keySet,
    offline,
  });

  const overlay = useMemo((): OrderingOverlay | null => {
    if (!ordering) return null;
    const nodes = new Map<string, OrderingNode>();
    for (const layer of ordering.layers) for (const node of layer.nodes) nodes.set(node.nodeId, node);
    const nodeAnswers = new Map<string, FollowUp[]>();
    for (const followup of ordering.followups) {
      const { target } = followup;
      if (target.kind === "node") {
        nodeAnswers.set(target.id, [...(nodeAnswers.get(target.id) ?? []), followup]);
      }
    }
    return {
      repositoryId,
      number,
      ordering,
      nodes,
      nodeAnswers,
      onDismiss: (nodeId, dismissed) => {
        updateOrdering((current) => ({
          ...current,
          layers: current.layers.map((layer) => ({
            ...layer,
            nodes: layer.nodes.map((node) =>
              node.nodeId === nodeId ? { ...node, explanationDismissed: dismissed } : node,
            ),
          })),
        }));
        core
          .setExplanationDismissed(repositoryId, number, ordering.id, nodeId, dismissed)
          .catch(reloadOrdering);
      },
      onDeleteAnswer: (followup) => {
        updateOrdering((current) => ({
          ...current,
          followups: current.followups.filter((other) => other.id !== followup.id),
        }));
        core.deleteFollowup(repositoryId, number, ordering.id, followup.id).catch(reloadOrdering);
      },
    };
  }, [
    ordering,
    repositoryId,
    number,
    updateOrdering,
    reloadOrdering,
  ]);

  return (
    <div ref={panel.root} className="flex h-full flex-col">
      <ViewerToolbar
        view={view}
        progress={progress}
        active={active}
        sidebar={{
          open: panel.shown,
          label: panel.shown ? "Hide outline (⌘⇧L)" : "Show outline (⌘⇧L)",
          onToggle: panel.toggle,
        }}
        end={<GenerateButton flow={generate} hasOrdering={!!ordering} keySet={keySet} />}
        viewedFold={load.state === "ready" ? viewedFold : null}
      >
        {toolbarExtras}
        <DirectionToggle direction={direction} onChange={setDirection} />
      </ViewerToolbar>
      {generate.popover}
      {runState.running && (
        <div className="flex shrink-0 items-center gap-2 border-b border-separator bg-accent/[0.06] px-4 py-1.5 text-sm text-muted">
          <Spinner className="text-accent" />
          <span className="min-w-0 flex-1">
            Generating the ordering: one request, which can take a minute or two. Keep reading;
            it shows here when it arrives.
          </span>
        </div>
      )}
      {runState.error && !runState.running && (
        <div className="flex shrink-0 items-center gap-2 border-b border-separator bg-danger/10 px-4 py-1.5 text-sm text-danger">
          <span className="selectable min-w-0 flex-1">
            The ordering run failed: {runState.error}
          </span>
          <Button onClick={() => dismissRunError(repositoryId, number)}>Dismiss</Button>
        </div>
      )}
      {ordering?.stale && !runState.running && (
        <div className="flex shrink-0 items-center gap-2 border-b border-separator bg-warning/10 px-4 py-1.5 text-sm">
          <span aria-hidden="true" className="text-accent">
            ✦
          </span>
          <span className="min-w-0 flex-1 text-muted">
            Generated for{" "}
            <span className="font-mono text-fg">{revisionLabel(ordering, pinned.headOid)}</span>.
            {ordering.changedNodes > 0
              ? ` Unchanged steps keep their notes; ${ordering.changedNodes} changed or new ${ordering.changedNodes === 1 ? "step has" : "steps have"} none yet.`
              : " Every step is unchanged, so each keeps its notes."}
          </span>
          <button
            type="button"
            disabled={generate.disabledReason !== null}
            title={generate.disabledReason ?? "Shows the cost first"}
            className="shrink-0 rounded px-1.5 text-sm font-medium text-accent hover:bg-accent/10 disabled:text-subtle"
            onClick={(event) => generate.request(event.currentTarget)}
          >
            Regenerate
          </button>
        </div>
      )}

      {load.state === "loading" ? (
        <Centered>Laying out the flow…</Centered>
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
          panel={panel}
          onProgress={setProgress}
          onViewedFold={setViewedFold}
          overlay={overlay}
          drafts={drafts}
          threads={threads}
          reveal={reveal}
          links={codeLinksOf(pr)}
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
  panel,
  onProgress,
  onViewedFold,
  overlay,
  drafts,
  threads,
  links,
  reveal,
}: {
  repositoryId: RepositoryId;
  number: number;
  view: DiffView;
  built: PrStructure;
  initialReview: ReviewState;
  active: boolean;
  panel: ViewerPanel;
  onProgress: (progress: ReviewProgressSummary | null) => void;
  onViewedFold: (fold: ViewedFold | null) => void;
  /** The ordering run's notes and questions; null without an ordering. */
  overlay: OrderingOverlay | null;
  drafts?: DraftsSource;
  threads?: ThreadsSource;
  links?: CodeLinks;
  reveal: RevealRequest | null;
}) {
  const sections = built.structure.sections;
  const layout = useMemo(() => buildStream(view, built), [view, built]);
  const { cards, nodes } = layout;

  // What the ordering run adds to the stream: which rows, and what labels and chips show.
  const overlayRows = useMemo((): StreamOverlayRows | null => {
    if (!overlay) return null;
    return {
      summary: summaryHasContent(overlay),
      nodeNotes: (node) =>
        !!nodes[node] && nodeHasNotes(overlay, nodes[node].node.id, nodes[node].labelled),
    };
  }, [overlay, nodes]);
  const nodeLlm = useMemo(
    (): (NodeLlm | null)[] | null =>
      overlay
        ? nodes.map((entry) => {
            const note = overlay.nodes.get(entry.node.id);
            return {
              flag: note?.lookClosely ?? null,
              hiddenExplanation: !!note?.explanation && note.explanationDismissed,
            };
          })
        : null,
    [overlay, nodes],
  );
  const railNotes = useMemo(
    (): (RailNote | null)[] | null =>
      overlay
        ? nodes.map((entry) => {
            const note = overlay.nodes.get(entry.node.id);
            return { flag: note?.lookClosely ?? null, explanation: note?.explanation ?? null };
          })
        : null,
    [overlay, nodes],
  );
  const overlayRef = useRef(overlay);
  overlayRef.current = overlay;
  const onNodeLlm = useCallback(
    (index: number, action: NodeLlmAction) => {
      const current = overlayRef.current;
      const id = nodes[index]?.node.id;
      if (!current || !id) return;
      if (action === "showExplanation") current.onDismiss(id, false);
    },
    [nodes],
  );

  // Applied state is per file of the view, shared with the tree view through the core.
  const target = useMemo(() => ({ number }), [number]);
  const review = useReview(repositoryId, target, view.files, initialReview, view.commits.head);
  const flags = review?.flags ?? null;

  // ── Layers: their blocks, applied state and collapsing ──────────────────────────────────────
  /** Per section, the change blocks its cards show (what its eye applies). */
  const sectionBlocks = useMemo(() => {
    const blocks = sections.map((): BlockAt[] => []);
    const seen = sections.map(() => new Set<string>());
    for (const card of cards) {
      for (const block of card.blocks) {
        const key = `${card.file}:${block}`;
        if (seen[card.section]?.has(key)) continue;
        seen[card.section]?.add(key);
        blocks[card.section]?.push({ file: card.file, block });
      }
    }
    return blocks;
  }, [sections, cards]);
  /** Per section, per block: applied (the section collapses like a file once all are). */
  const sectionFlags = useMemo(
    () =>
      flags
        ? sectionBlocks.map((blocks) => blocks.map((at) => !!flags[at.file]?.[at.block]))
        : null,
    [flags, sectionBlocks],
  );
  const [sectionStates, setSectionStates] = useState<Record<number, FileState>>({});
  const updateSection = useCallback(
    (section: number, change: (state: FileState) => FileState) =>
      setSectionStates((current) => ({ ...current, [section]: change(current[section] ?? {}) })),
    [],
  );
  // One hunk at a time keeps viewed sections open, so `j`/`k` step through every hunk.
  const [oneHunk] = usePreference(ONE_HUNK_AT_A_TIME, false);
  const sectionCollapse = useAppliedCollapse(
    sectionFlags,
    sectionStates,
    updateSection,
    !oneHunk,
  );
  const collapsedSections = sectionCollapse.states;
  const isCollapsedSection = useCallback(
    (section: number) => !!collapsedSections[section]?.collapsed,
    [collapsedSections],
  );
  /** Sections hidden in a collapsed section. */
  const folded = useMemo(() => {
    const out = new Set<number>();
    cards.forEach((card, index) => isCollapsedSection(card.section) && out.add(index));
    return out;
  }, [cards, isCollapsedSection]);
  const collapsedRef = useRef(collapsedSections);
  collapsedRef.current = collapsedSections;
  const { toggleCollapsed: toggleSection } = sectionCollapse;
  /** Shows a section if it's collapsed; says whether it was. */
  const expandSection = useCallback(
    (section: number) => {
      if (!collapsedRef.current[section]?.collapsed) return false;
      toggleSection(section);
      return true;
    },
    [toggleSection],
  );
  const unfold = useCallback(
    (card: number) => {
      const section = cards[card]?.section;
      if (section !== undefined) expandSection(section);
    },
    [cards, expandSection],
  );
  const sectionStateOf = useCallback(
    (section: number): AppliedState | null => {
      const flagsOf = sectionFlags?.[section];
      if (!flagsOf || flagsOf.length === 0) return null;
      const applied = flagsOf.filter(Boolean).length;
      return applied === 0 ? "unapplied" : applied === flagsOf.length ? "applied" : "partiallyApplied";
    },
    [sectionFlags],
  );
  const onToggleSectionApplied = useCallback(
    (section: number) => {
      const state = sectionStateOf(section);
      if (!review || state === null) return;
      review.setBlocksApplied(sectionBlocks[section] ?? [], state !== "applied");
    },
    [review, sectionStateOf, sectionBlocks],
  );

  // ── The stream ──────────────────────────────────────────────────────────────────────────────
  /** The node at the top of the stream (the rail's "you are here"). */
  const [activeNode, setActiveNode] = useState(0);
  /** The node `n`/`p` or the rail went to last; its label is highlighted. */
  const [focusNode, setFocusNode] = useState<number | null>(null);
  /** A node to scroll to once its (just expanded) section or card shows its rows. */
  const [nodeTarget, setNodeTarget] = useState<number | null>(null);
  /** A card to scroll to once its (just expanded) section shows it. */
  const [cardTarget, setCardTarget] = useState<number | null>(null);

  const items = useMemo(
    (): StreamItems => ({
      files: cards.map((card) => card.shown),
      source: cards.map((card) => card.file),
      blocks: cards.map((card) => card.blocks),
      // A card holding part of its file (or reading it out of order) shows the whole file in
      // full, its hunks listing only the card's blocks: other cards' changes there read as
      // resulting code and have nothing to apply here.
      whole: cards.map((card) => wholeFileOf(card, view.files[card.file])),
    }),
    [cards, view],
  );
  const arrange = useCallback(
    (model: StreamModel, files: readonly DiffFile[], only: ReadonlySet<number> | null) =>
      layoutStream(layout, sections, model, overlayRows, isCollapsedSection, files, only),
    [layout, sections, overlayRows, isCollapsedSection],
  );
  /** The stream's layout, for callbacks the stream needs before it has one. */
  const structureRef = useRef<StructureModel | null>(null);
  /** A focused hunk's node becomes the one `n`/`p` move on from. */
  const onFocusStop = useCallback(
    (card: number, hunk: number | null) => {
      const structure = structureRef.current;
      const own = hunk === null || !structure ? hunk : toCardHunk(structure, card, hunk);
      const owner = own === null || own < 0 ? -1 : (cards[card]?.hunkOwner[own] ?? -1);
      setFocusNode(owner >= 0 ? owner : null);
    },
    [cards],
  );

  // "Also in": the same file's card in another section, as one small button.
  const jumpToFileRef = useRef<(card: number) => void>(() => {});
  const fileActions = useCallback(
    (_file: DiffFile, index: number): ReactNode => {
      const card = cards[index];
      if (!card || card.alsoIn.length === 0) return null;
      const places = card.alsoIn.map((ref) => ({
        name: ref.name,
        number: ref.number,
        card: cards.findIndex(
          (other) => other.file === card.file && sections[other.section]?.number === ref.number,
        ),
      }));
      return <AlsoInButton places={places} onJump={(target) => jumpToFileRef.current(target)} />;
    },
    [cards, sections],
  );

  const stream = useReviewStream({
    repositoryId,
    view,
    number,
    review,
    active,
    items,
    arrange,
    fileActions,
    drafts,
    threads,
    onFocusStop,
    folded,
    unfold,
    onProgress,
    links,
    revealLine: reveal?.at ?? null,
    onLineRevealed: reveal?.onRevealed,
  });
  const { model, streamRef, context, progress, states, setFocus, toggleCollapsed } = stream;
  // "Expand viewed files" also opens the sections that collapsed once fully applied.
  useViewedFoldReport(
    stream.viewed,
    oneHunk
      ? null
      : {
          count: sectionCollapse.viewed.count,
          expanded: sectionCollapse.viewed.expanded,
          setExpanded: sectionCollapse.setViewedExpanded,
        },
    onViewedFold,
  );
  structureRef.current = model;
  /** A node's first hunk as the stream numbers it (null when the stream doesn't show it). */
  const streamHunkOf = useCallback(
    (entry: { card: number; firstHunk: number | null }) => {
      if (entry.firstHunk === null) return null;
      const hunk = toStreamHunk(model, entry.card, entry.firstHunk);
      return hunk >= 0 ? hunk : null;
    },
    [model],
  );

  // Per section: hunks applied of total, and its files.
  const sectionProgress = useMemo(() => {
    const totals = sections.map(() => ({ hunks: { applied: 0, total: 0 }, files: 0 }));
    cards.forEach((card, index) => {
      const entry = totals[card.section];
      if (!entry) return;
      entry.files++;
      if (progress) addProgress(entry.hunks, progress[index]);
    });
    return totals;
  }, [sections, cards, progress]);

  // Per node: applied, partially or not (the rail's chips and the labels' checks). Per section:
  // change blocks applied of total (the rail's progress bars).
  const nodeStates = useMemo(
    () =>
      flags
        ? nodes.map((entry): AppliedState => {
            let applied = 0;
            for (const at of entry.blocks) if (flags[at.file]?.[at.block]) applied++;
            if (applied === 0) return "unapplied";
            return applied === entry.blocks.length ? "applied" : "partiallyApplied";
          })
        : null,
    [flags, nodes],
  );
  const railProgress = useMemo(
    () =>
      sectionFlags
        ? sectionFlags.map((blocks): Progress => ({
            applied: blocks.filter(Boolean).length,
            total: blocks.length,
          }))
        : null,
    [sectionFlags],
  );

  // What each node's label says beyond the node: worked out once per structure.
  const nodeFacts = useMemo(
    (): NodeFacts[] =>
      nodes.map((entry, index) => ({
        cycleNames:
          entry.node.cycle === null
            ? []
            : cycleMates(index, layout).map((mate) => nodeName(nodes[mate].node)),
        sharedWith: entry.sharedWith === null ? null : nodeName(nodes[entry.sharedWith].node),
      })),
    [layout, nodes, sections],
  );

  const scrollToNode = useCallback(
    (node: number) => {
      const row = model.nodeRows[node];
      if (row === undefined) return;
      const type = model.rows[row]?.type;
      // A node shown by its file header (or folded into its section's) goes just below the band.
      streamRef.current?.scrollToRow(
        row,
        type === "file" ? "file" : type === "section" ? "top" : "content",
      );
    },
    [model, streamRef],
  );

  const jumpToFile = useCallback(
    (card: number) => {
      setFocus({ file: card, hunk: null });
      setFocusNode(null);
      const section = cards[card]?.section;
      if (section !== undefined && expandSection(section)) setCardTarget(card);
      else streamRef.current?.scrollToFile(card);
    },
    [cards, expandSection, setFocus, streamRef],
  );
  jumpToFileRef.current = jumpToFile;

  /** Focus a node and the hunk showing its first change (if the stream shows that hunk). */
  const focusOnNode = useCallback(
    (index: number) => {
      const entry = nodes[index];
      if (!entry) return;
      setFocusNode(index);
      const { card } = entry;
      const hunk = streamHunkOf(entry);
      const shown = model.stops.some((stop) => stop.file === card && stop.hunk === hunk);
      setFocus({ file: card, hunk: shown ? hunk : null });
    },
    [nodes, model, setFocus, streamHunkOf],
  );

  /**
   * Go to a node: scroll its label (or its file's header) to the top and focus it. With
   * `expand`, a collapsed section or file opens first, since the reviewer asked to see that node
   * (a chip or a link); `n`/`p` don't open anything.
   */
  const jumpToNode = useCallback(
    (index: number, expand: boolean) => {
      const entry = nodes[index];
      if (!entry) return;
      if (expand) {
        const openedSection = expandSection(entry.section);
        const openedFile = !!states[entry.card]?.collapsed;
        if (openedFile) toggleCollapsed(entry.card);
        if (openedSection || openedFile) {
          setFocusNode(index);
          setFocus({ file: entry.card, hunk: streamHunkOf(entry) });
          setNodeTarget(index);
          return;
        }
      }
      focusOnNode(index);
      scrollToNode(index);
    },
    [nodes, states, expandSection, toggleCollapsed, focusOnNode, scrollToNode, setFocus],
  );
  const selectNode = useCallback((index: number) => jumpToNode(index, true), [jumpToNode]);

  // A chip or a link opened a section or file: scroll once the stream shows its rows.
  useEffect(() => {
    if (nodeTarget === null) return;
    scrollToNode(nodeTarget);
    setNodeTarget(null);
  }, [model, nodeTarget, scrollToNode]);
  useEffect(() => {
    if (cardTarget === null) return;
    streamRef.current?.scrollToFile(cardTarget);
    setCardTarget(null);
  }, [model, cardTarget, streamRef]);

  const jumpToSection = useCallback(
    (section: number) => {
      const first = cards.findIndex((card) => card.section === section);
      if (first >= 0) setFocus({ file: first, hunk: null });
      streamRef.current?.scrollToRow(model.sectionRows[section], "top");
    },
    [cards, model, setFocus, streamRef],
  );

  // n/p: nodes, in reading order (j/k and v are the shared stream's). Nodes shown by one row (a
  // collapsed file's header, a collapsed section's) count as one stop.
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.metaKey || event.ctrlKey || event.altKey || isEditable(event.target)) return;
      const handle = streamRef.current;
      if (!handle || (event.key !== "n" && event.key !== "p")) return;
      event.preventDefault();
      const { nodeRows } = model;
      if (nodes.length === 0) return;
      const firstAt = (node: number) => {
        let first = node;
        while (first > 0 && nodeRows[first - 1] === nodeRows[node]) first--;
        return first;
      };
      // Move on from the node n/p went to while its label is in view, else from the node in
      // view.
      const base =
        focusNode !== null &&
        nodeRows[focusNode] !== undefined &&
        handle.isRangeVisible(nodeRows[focusNode], nodeRows[focusNode])
          ? focusNode
          : Math.max(0, activeNode);
      let target: number;
      if (event.key === "n") {
        target = base + 1;
        while (target < nodes.length && nodeRows[target] === nodeRows[base]) target++;
        if (target >= nodes.length) return;
      } else {
        // Back to the start of the node in view when its label has scrolled past.
        const start = firstAt(base);
        target =
          base !== focusNode && nodeRows[start] < handle.topRow()
            ? start
            : start > 0
              ? firstAt(start - 1)
              : -1;
        if (target < 0) return;
      }
      jumpToNode(target, false);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, model, focusNode, activeNode, nodes, jumpToNode, streamRef]);

  // ── Rows of its own ─────────────────────────────────────────────────────────────────────────
  const jumpFromLabel = useCallback((index: number) => jumpToNode(index, false), [jumpToNode]);
  /** A section shows collapsed; never while ⌘F shows only the files with a match. */
  const { finding } = stream;
  const showsCollapsed = useCallback(
    (section: number) => finding === null && isCollapsedSection(section),
    [finding, isCollapsedSection],
  );
  const renderHost = useCallback(
    (row: HostRow, pinned: boolean): ReactNode => {
      const own = row as Exclude<StructureRow, Row>;
      switch (own.type) {
        case "section": {
          const { section } = own;
          const entry = pinned && activeNode >= 0 ? nodes[activeNode] : undefined;
          const crumb =
            entry && entry.section === section && !showsCollapsed(section)
              ? {
                  module: sections[section]?.modules[entry.module]?.name ?? "",
                  node: nodeName(entry.node),
                }
              : null;
          return (
            <SectionHeader
              section={sections[section]}
              files={sectionProgress[section]?.files ?? 0}
              hunks={progress ? sectionProgress[section]?.hunks : undefined}
              pinned={pinned}
              crumb={crumb}
              collapsed={showsCollapsed(section)}
              // Folding the section the reader is in lands on its header (the stream's anchor).
              // While finding, every section with a match is open (and stays as it was after).
              onToggleCollapsed={() => finding === null && toggleSection(section)}
              applied={sectionStateOf(section)}
              onToggleApplied={() => onToggleSectionApplied(section)}
            />
          );
        }
        case "module":
          return <ModuleHeader name={sections[own.section]?.modules[own.module]?.name ?? ""} />;
        case "node": {
          const entry = nodes[own.node];
          if (!entry) return null;
          return (
            <NodeLabel
              index={own.node}
              entry={entry}
              state={nodeStates?.[own.node] ?? null}
              focused={focusNode === own.node}
              facts={nodeFacts[own.node]}
              onFocus={focusOnNode}
              onJump={jumpFromLabel}
              llm={nodeLlm?.[own.node] ?? null}
              onLlm={onNodeLlm}
            />
          );
        }
        case "summary":
          return overlay ? <SummaryCard overlay={overlay} /> : null;
        case "nodeNotes": {
          const entry = nodes[own.node];
          return overlay && entry ? (
            <NodeNotes
              overlay={overlay}
              nodeId={entry.node.id}
              labelled={entry.labelled}
            />
          ) : null;
        }
      }
    },
    [
      activeNode,
      nodes,
      sections,
      sectionProgress,
      progress,
      overlay,
      finding,
      showsCollapsed,
      toggleSection,
      expandSection,
      sectionStateOf,
      onToggleSectionApplied,
      model,
      streamRef,
      nodeStates,
      focusNode,
      nodeFacts,
      focusOnNode,
      jumpFromLabel,
      nodeLlm,
      onNodeLlm,
    ],
  );
  const activeAt = useCallback((row: number) => nodeAt(model, cards, row), [model, cards]);
  const band = useMemo(
    () => ({ height: SECTION_ROW_HEIGHT, rows: model.sectionRows }),
    [model.sectionRows],
  );

  return (
    <div className="relative flex min-h-0 flex-1">
      {panel.shown && (
        // The outline takes the file tree's place.
        <aside data-viewer-panel className={viewerPanelClass(panel)}>
          <Outline
            layout={layout}
            sections={sections}
            nodeStates={nodeStates}
            sectionProgress={railProgress}
            activeNode={activeNode}
            onSelectNode={(node) => {
              selectNode(node);
              panel.picked();
            }}
            onSelectSection={(section) => {
              jumpToSection(section);
              panel.picked();
            }}
            notes={railNotes}
          />
          <KeyHints second="nodes" stream={stream} />
        </aside>
      )}
      <div className="relative flex min-w-0 flex-1 flex-col">
        {stream.banners}
        <div className="min-h-0 flex-1" onContextMenu={stream.onContextMenu}>
          <DiffStream
            ref={streamRef}
            model={model}
            context={context}
            renderHost={renderHost}
            estimateHost={estimateHost}
            band={band}
            tail
            activeAt={activeAt}
            onActiveChange={setActiveNode}
            {...stream.streamProps}
          />
        </div>
        {stream.overlay}
      </div>
    </div>
  );
}

/** Estimated heights of the rows the view adds (measured once rendered). */
function estimateHost(row: HostRow): number {
  const own = row as Exclude<StructureRow, Row>;
  switch (own.type) {
    case "section":
      return SECTION_ROW_HEIGHT;
    case "module":
      return MODULE_ROW_HEIGHT;
    case "node":
      return NODE_ROW_HEIGHT;
    default:
      return OVERLAY_ROW_ESTIMATE[own.type];
  }
}

/**
 * A file header's "also in": the file has changes in other sections too. One small button with
 * their count: it goes straight to the one other section, or lists them.
 */
function AlsoInButton({
  places,
  onJump,
}: {
  /** `card`: the file's card in that section; -1 when it isn't in the stream. */
  places: { name: string; number: number; card: number }[];
  onJump: (card: number) => void;
}) {
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const only = places.length === 1 ? places[0] : null;
  return (
    <>
      <button
        type="button"
        disabled={!!only && only.card < 0}
        aria-haspopup={only ? undefined : "menu"}
        aria-expanded={only ? undefined : !!anchor}
        title={`This file also has changes in ${places
          .map((place) => `section ${place.number}: ${place.name}`)
          .join(", ")}`}
        className="inline-flex h-6 shrink-0 items-center gap-1 rounded px-1.5 text-xs font-medium tabular-nums text-accent hover:bg-accent/10 disabled:text-subtle"
        onClick={(event) => {
          event.stopPropagation();
          if (only) onJump(only.card);
          else setAnchor(anchor ? null : event.currentTarget);
        }}
      >
        <CrossReferenceIcon size={13} />
        {places.length}
      </button>
      {anchor && (
        <AnchoredPopover
          anchor={anchor}
          align="end"
          label="Also in"
          onDismiss={() => setAnchor(null)}
          className="w-64 py-1"
        >
          {/* React events still bubble through the portal to the file header (it collapses). */}
          <div onClick={(event) => event.stopPropagation()}>
          <p className="px-3 pb-1 pt-0.5 text-xs font-semibold text-muted">Also in</p>
          {places.map((place) => (
            <button
              key={place.number}
              type="button"
              disabled={place.card < 0}
              className="flex w-full items-center gap-2 px-3 py-1 text-left text-sm hover:bg-fg/[0.05] disabled:text-subtle"
              onClick={(event) => {
                event.stopPropagation();
                setAnchor(null);
                onJump(place.card);
              }}
            >
              <span className="shrink-0 tabular-nums text-muted">{place.number}</span>
              <span className="truncate">{place.name}</span>
            </button>
          ))}
          </div>
        </AnchoredPopover>
      )}
    </>
  );
}

/** A card's whole file for showing it in full; null when the card already is its file. */
function wholeFileOf(card: Card, file: DiffFile | undefined): DiffFile | null {
  if (!file || card.shown === file) return null;
  const own = new Set(card.blocks);
  return {
    ...file,
    hunks: file.hunks.map((hunk) => {
      const blocks = hunk.blocks.filter((block) => own.has(block));
      return blocks.length === hunk.blocks.length ? hunk : { ...hunk, blocks };
    }),
  };
}
