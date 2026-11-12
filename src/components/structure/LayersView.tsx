/**
 * The Layers view of a followed PR (spec: user stories 92–108; tickets 21, 23–25): its
 * changes grouped by layer, then module, then file, then node (changed symbol), read from
 * foundations to entry points (or the other way round) in the structure engine's order, with
 * sticky layer headers and a breadcrumb of the node in view. Built offline by the core's
 * structure engine; no LLM.
 *
 * It is the tree view's viewer with another order: the same stream (`DiffStream`), rows and
 * review hook (`../diff/ReviewStream.tsx`), so everything the tree view does works here too
 * (applying, peeking, reopened blocks, threads, drafts and the comment box, open in editor, the
 * sticky hunk header, lines left). Its items are **sections**: each file shows only the display
 * hunks holding the blocks of its nodes in that layer, grouped under node labels (see
 * `model.ts`); layer and module headers and node labels are rows of its own between them.
 *
 * Layers collapse like files: a chevron on the header, and a fully applied layer starts (and ends
 * up) collapsed. The eye on a layer header applies or un-applies every change in it at once.
 *
 * Keyboard, in reading order: `j`/`k` hunks, `n`/`p` nodes, `v` applies the current hunk and moves
 * to the next unapplied one, `⌥` (held) peeks, `c` comments, `o` opens in the editor.
 *
 * The depth rail (`DepthRail.tsx`) takes the file tree's place on the left.
 *
 * **Ordering runs** (tickets 26–29, `../ordering/`): nothing runs on its own. Generate in the
 * toolbar shows the estimate, then runs on Run. With an ordering, the summary card opens the
 * stream; "LLM order" (a global preference) reads the model's layers and node order, with
 * narratives under the layer headers (and behind their ✦ Narrative button) and transition notes
 * after each layer; "Graph order" is the engine's. In both, explanations sit under their node's
 * label (dismissible), look-closely flags show on labels and chips, and Ask (labels, layer
 * headers, the summary) opens a question box whose answers stay where they were asked. An
 * ordering made for another revision shows with a stale banner and Regenerate.
 */
import { SortAscIcon, SortDescIcon, SparkleIcon, WorkflowIcon } from "@primer/octicons-react";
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
  type FollowUpTarget,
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
import { usePreference } from "../diff/preferences";
import {
  HIDE_WHITESPACE,
  KeyHints,
  ViewerToolbar,
  isEditable,
  useReviewStream,
  type StreamItems,
} from "../diff/ReviewStream";
import {
  useReview,
  type BlockAt,
  type Progress,
  type ReviewProgressSummary,
} from "../diff/review";
import type { DraftsSource } from "../drafts/useComments";
import { arrangeByOrdering, orderingShape } from "../ordering/arrange";
import { revisionLabel } from "../ordering/format";
import { GenerateButton, useGenerate } from "../ordering/Generate";
import { AskButton, Spinner, clearQuestionDraft } from "../ordering/notes";
import {
  bumpLlmCost,
  dismissRunError,
  useLlmKeySet,
  useOrdering,
  useOrderingRun,
} from "../ordering/store";
import {
  LayerIntro,
  NodeNotes,
  SummaryCard,
  TransitionNote,
  layerHasIntro,
  nodeHasNotes,
  type OrderingOverlay,
} from "../ordering/StreamNotes";
import { useOffline } from "../publish/online";
import type { ThreadsSource } from "../threads/useThreads";
import { Button, IconButton } from "../ui";
import { DepthRail, type RailNote } from "./DepthRail";
import {
  LayerHeader,
  ModuleHeader,
  NodeLabel,
  type NodeFacts,
  type NodeLlm,
  type NodeLlmAction,
} from "./headers";
import {
  LAYER_ROW_HEIGHT,
  MODULE_ROW_HEIGHT,
  NODE_ROW_HEIGHT,
  OVERLAY_ROW_ESTIMATE,
  buildStream,
  layoutStream,
  nodeAt,
  type StreamOverlayRows,
  type StructureRow,
} from "./model";
import { cycleMates, nodeName, wrongDirectionLayers } from "./nodes";
import { useOrderingMode, useReadingDirection, type OrderingMode } from "./preferences";
import { Segmented, type SegmentedOption } from "./Segmented";

const ORDERING_MODES: readonly SegmentedOption<OrderingMode>[] = [
  {
    value: "llm",
    label: "LLM order",
    title: "The ordering run's layers and reading order, with its narratives",
    icon: <SparkleIcon size={14} />,
  },
  {
    value: "graph",
    label: "Graph order",
    title: "The structure engine's layers and dependency order",
    icon: <WorkflowIcon size={14} />,
  },
];

/**
 * Reading direction, one button that flips it. The icons follow the layer stack: dependencies
 * first reads it upwards from the foundations, entry points first downwards from the top.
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
    <IconButton
      label={`Reading direction: ${current.label}`}
      title={`${current.label}\n${current.title}\nClick for ${DIRECTIONS[current.other].label.toLowerCase()}.`}
      onClick={() => onChange(current.other)}
    >
      {current.icon}
    </IconButton>
  );
}

type Load =
  | { state: "loading" }
  | { state: "ready"; view: DiffView; built: PrStructure; review: ReviewState }
  | { state: "error"; message: string };

function sameRevision(a: DiffCommits, b: DiffCommits): boolean {
  return a.head === b.head && a.base === b.base && a.mergeBase === b.mergeBase;
}

export function LayersView({
  pr,
  repositoryName,
  active,
  toolbarExtras,
  onViewChange,
  drafts,
  threads,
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

  // ── The ordering run (tickets 26–29): nothing here runs on its own ─────────────────────────
  const offline = useOffline();
  const keySet = useLlmKeySet(active);
  const { load: orderingLoad, update: updateOrdering, reload: reloadOrdering } = useOrdering(
    repositoryId,
    number,
    commitsKey,
    noiseVersion,
  );
  const ordering = orderingLoad.state === "ready" ? orderingLoad.ordering : null;
  const [orderingMode, setOrderingMode] = useOrderingMode();
  const llmOrder = !!ordering && orderingMode === "llm";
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

  // LLM order: the structure rearranged into the ordering's layers (only when those change).
  const shape = orderingShape(llmOrder ? ordering : null);
  const orderingRef = useRef(ordering);
  orderingRef.current = ordering;
  const arranged = useMemo(() => {
    const current = orderingRef.current;
    if (load.state !== "ready" || !shape || !current) return null;
    const result = arrangeByOrdering(load.built.structure, current);
    return {
      built: { ...load.built, structure: result.structure } satisfies PrStructure,
      layers: result.layers,
    };
  }, [load, shape]);

  // Questions: one Ask box at a time.
  const [asking, setAsking] = useState<FollowUpTarget | null>(null);
  const [askPending, setAskPending] = useState(false);
  const [askError, setAskError] = useState<string | null>(null);
  useEffect(() => {
    setAsking(null);
    setAskError(null);
  }, [ordering?.id]);

  const askDisabled = !ordering
    ? "Generate an ordering first."
    : ordering.stale
      ? `This ordering was generated for revision ${revisionLabel(ordering, pinned.headOid)}. Regenerate it to ask about this revision.`
      : keySet === false
        ? "Add an Anthropic API key in Settings › LLM to ask questions."
        : offline
          ? "Offline: questions need the Anthropic API."
          : null;

  const overlay = useMemo((): OrderingOverlay | null => {
    if (!ordering) return null;
    const nodes = new Map<string, OrderingNode>();
    for (const layer of ordering.layers) for (const node of layer.nodes) nodes.set(node.nodeId, node);
    const nodeAnswers = new Map<string, FollowUp[]>();
    const layerAnswers = new Map<string, FollowUp[]>();
    for (const followup of ordering.followups) {
      const { target } = followup;
      if (target.kind === "node") {
        nodeAnswers.set(target.id, [...(nodeAnswers.get(target.id) ?? []), followup]);
      } else if (target.kind === "layer" && llmOrder) {
        layerAnswers.set(target.title, [...(layerAnswers.get(target.title) ?? []), followup]);
      }
    }
    return {
      repositoryId,
      number,
      ordering,
      layers: llmOrder ? (arranged?.layers ?? null) : null,
      nodes,
      nodeAnswers,
      layerAnswers,
      asking,
      askPending,
      askError,
      askDisabled,
      onAsk: (target) => {
        setAsking(target);
        setAskError(null);
      },
      onCancelAsk: () => {
        setAsking(null);
        setAskError(null);
      },
      onSend: (target, question) => {
        setAskPending(true);
        setAskError(null);
        core.askFollowup(repositoryId, number, target, question).then(
          (followup) => {
            updateOrdering((current) => ({
              ...current,
              followups: [...current.followups, followup],
            }));
            clearQuestionDraft(repositoryId, number, target);
            setAsking(null);
            setAskPending(false);
            bumpLlmCost();
          },
          (error) => {
            setAskError(errorMessage(error));
            setAskPending(false);
            // A failure the API billed is in the ledger too.
            bumpLlmCost();
          },
        );
      },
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
    llmOrder,
    arranged,
    asking,
    askPending,
    askError,
    askDisabled,
    repositoryId,
    number,
    updateOrdering,
    reloadOrdering,
  ]);

  return (
    <div className="flex h-full flex-col">
      <ViewerToolbar
        view={view}
        progress={progress}
        sidebar={{
          open: sidebarOpen,
          label: sidebarOpen ? "Hide depth rail" : "Show depth rail",
          onToggle: () => setSidebarOpen(!sidebarOpen),
        }}
        end={<GenerateButton flow={generate} hasOrdering={!!ordering} keySet={keySet} />}
      >
        {toolbarExtras}
        {ordering && (
          <Segmented
            label="Order"
            value={orderingMode}
            options={ORDERING_MODES}
            onChange={setOrderingMode}
          />
        )}
        {!llmOrder && (
          <DirectionToggle direction={direction} onChange={setDirection} />
        )}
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
              ? ` Unchanged nodes keep their place and notes; ${ordering.changedNodes} changed or new ${ordering.changedNodes === 1 ? "node is" : "nodes are"} in Unplaced.`
              : " Every node is unchanged, so each keeps its place and notes."}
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
          key={`${commitsKey}:${load.view.options.ignoreWhitespace}:${
            arranged ? `llm${ordering?.id}` : direction
          }`}
          repositoryId={repositoryId}
          number={number}
          view={load.view}
          built={arranged?.built ?? load.built}
          initialReview={load.review}
          active={active}
          sidebarOpen={sidebarOpen}
          onProgress={setProgress}
          overlay={overlay}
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
  overlay,
  drafts,
  threads,
}: {
  repositoryId: RepositoryId;
  number: number;
  view: DiffView;
  built: PrStructure;
  initialReview: ReviewState;
  active: boolean;
  sidebarOpen: boolean;
  onProgress: (progress: ReviewProgressSummary | null) => void;
  /** The ordering run's notes and questions; null without an ordering. */
  overlay: OrderingOverlay | null;
  drafts?: DraftsSource;
  threads?: ThreadsSource;
}) {
  const layers = built.structure.layers;
  const layout = useMemo(() => buildStream(view, built), [view, built]);
  const { sections, nodes } = layout;

  // What the ordering run adds to the stream: which rows, and what labels and chips show.
  const overlayRows = useMemo((): StreamOverlayRows | null => {
    if (!overlay) return null;
    const metas = overlay.layers;
    return {
      summary: true,
      layerIntro: (layer) => !!metas?.[layer] && layerHasIntro(overlay, metas[layer]),
      transition: (layer) => !!metas?.[layer]?.transition,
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
              askDisabled: overlay.askDisabled,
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
      if (action === "ask") current.onAsk({ kind: "node", id });
      else current.onDismiss(id, false);
    },
    [nodes],
  );

  // Applied state is per file of the view, shared with the tree view through the core.
  const target = useMemo(() => ({ number }), [number]);
  const review = useReview(repositoryId, target, view.files, initialReview, view.commits.head);
  const flags = review?.flags ?? null;

  // ── Layers: their blocks, applied state and collapsing ──────────────────────────────────────
  /** Per layer, the change blocks its sections show (what its eye applies). */
  const layerBlocks = useMemo(() => {
    const blocks = layers.map((): BlockAt[] => []);
    const seen = layers.map(() => new Set<string>());
    for (const section of sections) {
      for (const block of section.blocks) {
        const key = `${section.file}:${block}`;
        if (seen[section.layer]?.has(key)) continue;
        seen[section.layer]?.add(key);
        blocks[section.layer]?.push({ file: section.file, block });
      }
    }
    return blocks;
  }, [layers, sections]);
  /** Per layer, per block: applied (the layer collapses like a file once all are). */
  const layerFlags = useMemo(
    () =>
      flags
        ? layerBlocks.map((blocks) => blocks.map((at) => !!flags[at.file]?.[at.block]))
        : null,
    [flags, layerBlocks],
  );
  const [layerStates, setLayerStates] = useState<Record<number, FileState>>({});
  const updateLayer = useCallback(
    (layer: number, change: (state: FileState) => FileState) =>
      setLayerStates((current) => ({ ...current, [layer]: change(current[layer] ?? {}) })),
    [],
  );
  const layerCollapse = useAppliedCollapse(layerFlags, layerStates, updateLayer);
  const collapsedLayers = layerCollapse.states;
  const isCollapsedLayer = useCallback(
    (layer: number) => !!collapsedLayers[layer]?.collapsed,
    [collapsedLayers],
  );
  /** Sections hidden in a collapsed layer. */
  const folded = useMemo(() => {
    const out = new Set<number>();
    sections.forEach((section, index) => isCollapsedLayer(section.layer) && out.add(index));
    return out;
  }, [sections, isCollapsedLayer]);
  const collapsedRef = useRef(collapsedLayers);
  collapsedRef.current = collapsedLayers;
  const { toggleCollapsed: toggleLayer } = layerCollapse;
  /** Shows a layer if it's collapsed; says whether it was. */
  const expandLayer = useCallback(
    (layer: number) => {
      if (!collapsedRef.current[layer]?.collapsed) return false;
      toggleLayer(layer);
      return true;
    },
    [toggleLayer],
  );
  const unfold = useCallback(
    (section: number) => {
      const layer = sections[section]?.layer;
      if (layer !== undefined) expandLayer(layer);
    },
    [sections, expandLayer],
  );
  const layerStateOf = useCallback(
    (layer: number): AppliedState | null => {
      const flagsOf = layerFlags?.[layer];
      if (!flagsOf || flagsOf.length === 0) return null;
      const applied = flagsOf.filter(Boolean).length;
      return applied === 0 ? "unapplied" : applied === flagsOf.length ? "applied" : "partiallyApplied";
    },
    [layerFlags],
  );
  const onToggleLayerApplied = useCallback(
    (layer: number) => {
      const state = layerStateOf(layer);
      if (!review || state === null) return;
      review.setBlocksApplied(layerBlocks[layer] ?? [], state !== "applied");
    },
    [review, layerStateOf, layerBlocks],
  );

  // ── The stream ──────────────────────────────────────────────────────────────────────────────
  /** The node at the top of the stream (the rail's "you are here"). */
  const [activeNode, setActiveNode] = useState(0);
  /** The node `n`/`p` or the rail went to last; its label is highlighted. */
  const [focusNode, setFocusNode] = useState<number | null>(null);
  /** A node to scroll to once its (just expanded) layer or section shows its rows. */
  const [nodeTarget, setNodeTarget] = useState<number | null>(null);
  /** A section to scroll to once its (just expanded) layer shows it. */
  const [sectionTarget, setSectionTarget] = useState<number | null>(null);

  const items = useMemo(
    (): StreamItems => ({
      files: sections.map((section) => section.shown),
      source: sections.map((section) => section.file),
      blocks: sections.map((section) => section.blocks),
    }),
    [sections],
  );
  const arrange = useCallback(
    (model: StreamModel) => layoutStream(layout, layers, model, overlayRows, isCollapsedLayer),
    [layout, layers, overlayRows, isCollapsedLayer],
  );
  /** A focused hunk's node becomes the one `n`/`p` move on from. */
  const onFocusStop = useCallback(
    (section: number, hunk: number | null) => {
      const owner = hunk === null ? -1 : (sections[section]?.hunkOwner[hunk] ?? -1);
      setFocusNode(owner >= 0 ? owner : null);
    },
    [sections],
  );

  // "Also in Layer N": the same file's section in that layer.
  const jumpToFileRef = useRef<(section: number) => void>(() => {});
  const fileActions = useCallback(
    (_file: DiffFile, index: number): ReactNode => {
      const section = sections[index];
      if (!section) return null;
      // A whole-file node has no label: Ask sits in its file header.
      const wholeFile =
        overlay && section.nodes.length === 1 && section.nodes[0].kind === "file"
          ? section.nodes[0]
          : null;
      const ask = wholeFile && overlay && (
        <AskButton
          key="ask"
          disabledReason={overlay.askDisabled}
          onClick={() => overlay.onAsk({ kind: "node", id: wholeFile.id })}
        />
      );
      if (section.alsoIn.length === 0) return ask || null;
      const links = section.alsoIn.map((ref) => {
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
              if (target >= 0) jumpToFileRef.current(target);
            }}
          >
            Also in Layer {ref.number}
          </button>
        );
      });
      return (
        <>
          {ask}
          {links}
        </>
      );
    },
    [sections, layers, overlay],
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
  });
  const { model, streamRef, context, progress, states, setFocus, toggleCollapsed } = stream;

  // Per layer: hunks applied of total, and its files.
  const layerProgress = useMemo(() => {
    const totals = layers.map(() => ({ hunks: { applied: 0, total: 0 }, files: 0 }));
    sections.forEach((section, index) => {
      const entry = totals[section.layer];
      if (!entry) return;
      entry.files++;
      if (progress) addProgress(entry.hunks, progress[index]);
    });
    return totals;
  }, [layers, sections, progress]);

  // Per node: applied, partially or not (the rail's chips and the labels' checks). Per layer:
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
      layerFlags
        ? layerFlags.map((blocks): Progress => ({
            applied: blocks.filter(Boolean).length,
            total: blocks.length,
          }))
        : null,
    [layerFlags],
  );

  // What each node's label says beyond the node: worked out once per structure.
  const nodeFacts = useMemo(
    (): NodeFacts[] =>
      nodes.map((entry, index) => ({
        wrongLayers: entry.node.wrong_direction
          ? wrongDirectionLayers(entry.node, layout, layers)
          : [],
        cycleNames:
          entry.node.cycle === null
            ? []
            : cycleMates(index, layout).map((mate) => nodeName(nodes[mate].node)),
        sharedWith: entry.sharedWith === null ? null : nodeName(nodes[entry.sharedWith].node),
      })),
    [layout, nodes, layers],
  );

  const scrollToNode = useCallback(
    (node: number) => {
      const row = model.nodeRows[node];
      if (row === undefined) return;
      const type = model.rows[row]?.type;
      // A node shown by its file header (or folded into its layer's) goes just below the band.
      streamRef.current?.scrollToRow(
        row,
        type === "file" ? "file" : type === "layer" ? "top" : "content",
      );
    },
    [model, streamRef],
  );

  const jumpToFile = useCallback(
    (section: number) => {
      setFocus({ file: section, hunk: null });
      setFocusNode(null);
      const layer = sections[section]?.layer;
      if (layer !== undefined && expandLayer(layer)) setSectionTarget(section);
      else streamRef.current?.scrollToFile(section);
    },
    [sections, expandLayer, setFocus, streamRef],
  );
  jumpToFileRef.current = jumpToFile;

  /** Focus a node and the hunk showing its first change (if the stream shows that hunk). */
  const focusOnNode = useCallback(
    (index: number) => {
      const entry = nodes[index];
      if (!entry) return;
      setFocusNode(index);
      const { firstHunk, section } = entry;
      const shown = model.stops.some((stop) => stop.file === section && stop.hunk === firstHunk);
      setFocus({ file: section, hunk: shown ? firstHunk : null });
    },
    [nodes, model, setFocus],
  );

  /**
   * Go to a node: scroll its label (or its file's header) to the top and focus it. With
   * `expand`, a collapsed layer or file opens first, since the reviewer asked to see that node
   * (a chip or a link); `n`/`p` don't open anything.
   */
  const jumpToNode = useCallback(
    (index: number, expand: boolean) => {
      const entry = nodes[index];
      if (!entry) return;
      if (expand) {
        const openedLayer = expandLayer(entry.layer);
        const openedFile = !!states[entry.section]?.collapsed;
        if (openedFile) toggleCollapsed(entry.section);
        if (openedLayer || openedFile) {
          setFocusNode(index);
          setFocus({ file: entry.section, hunk: entry.firstHunk });
          setNodeTarget(index);
          return;
        }
      }
      focusOnNode(index);
      scrollToNode(index);
    },
    [nodes, states, expandLayer, toggleCollapsed, focusOnNode, scrollToNode, setFocus],
  );
  const selectNode = useCallback((index: number) => jumpToNode(index, true), [jumpToNode]);

  // A chip or a link opened a layer or file: scroll once the stream shows its rows.
  useEffect(() => {
    if (nodeTarget === null) return;
    scrollToNode(nodeTarget);
    setNodeTarget(null);
  }, [model, nodeTarget, scrollToNode]);
  useEffect(() => {
    if (sectionTarget === null) return;
    streamRef.current?.scrollToFile(sectionTarget);
    setSectionTarget(null);
  }, [model, sectionTarget, streamRef]);

  const jumpToLayer = useCallback(
    (layer: number) => {
      const first = sections.findIndex((section) => section.layer === layer);
      if (first >= 0) setFocus({ file: first, hunk: null });
      streamRef.current?.scrollToRow(model.layerRows[layer], "top");
    },
    [sections, model, setFocus, streamRef],
  );

  // n/p: nodes, in reading order (j/k and v are the shared stream's). Nodes shown by one row (a
  // collapsed file's header, a collapsed layer's) count as one stop.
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
  const renderHost = useCallback(
    (row: HostRow, pinned: boolean): ReactNode => {
      const own = row as Exclude<StructureRow, Row>;
      switch (own.type) {
        case "layer": {
          const { layer } = own;
          const entry = pinned && activeNode >= 0 ? nodes[activeNode] : undefined;
          const crumb =
            entry && entry.layer === layer && !isCollapsedLayer(layer)
              ? {
                  module: layers[layer]?.modules[entry.module]?.name ?? "",
                  node: nodeName(entry.node),
                }
              : null;
          const meta = overlay?.layers?.[layer] ?? null;
          return (
            <LayerHeader
              layer={layers[layer]}
              total={layers.length}
              files={layerProgress[layer]?.files ?? 0}
              hunks={progress ? layerProgress[layer]?.hunks : undefined}
              pinned={pinned}
              crumb={crumb}
              notes={meta}
              collapsed={isCollapsedLayer(layer)}
              // Folding the layer the reader is in lands on its header (the stream's anchor).
              onToggleCollapsed={() => toggleLayer(layer)}
              applied={layerStateOf(layer)}
              onToggleApplied={() => onToggleLayerApplied(layer)}
              ask={
                overlay && meta?.kind === "placed"
                  ? {
                      disabled: overlay.askDisabled,
                      onClick: () => {
                        overlay.onAsk({ kind: "layer", title: meta.title });
                        // The box opens under the layer's header.
                        expandLayer(layer);
                        streamRef.current?.scrollToRow(model.layerRows[layer], "top");
                      },
                    }
                  : null
              }
            />
          );
        }
        case "module":
          return <ModuleHeader name={layers[own.layer]?.modules[own.module]?.name ?? ""} />;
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
        case "layerIntro": {
          const meta = overlay?.layers?.[own.layer];
          return overlay && meta ? <LayerIntro overlay={overlay} layer={meta} /> : null;
        }
        case "transition": {
          const meta = overlay?.layers?.[own.layer];
          return meta ? <TransitionNote layer={meta} /> : null;
        }
        case "nodeNotes": {
          const entry = nodes[own.node];
          return overlay && entry ? (
            <NodeNotes
              overlay={overlay}
              nodeId={entry.node.id}
              name={nodeName(entry.node)}
              labelled={entry.labelled}
            />
          ) : null;
        }
      }
    },
    [
      activeNode,
      nodes,
      layers,
      layerProgress,
      progress,
      overlay,
      isCollapsedLayer,
      toggleLayer,
      expandLayer,
      layerStateOf,
      onToggleLayerApplied,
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
  const activeAt = useCallback((row: number) => nodeAt(model, sections, row), [model, sections]);
  const band = useMemo(
    () => ({ height: LAYER_ROW_HEIGHT, rows: model.layerRows }),
    [model.layerRows],
  );

  return (
    <div className="flex min-h-0 flex-1">
      {sidebarOpen && (
        // The depth rail takes the file tree's place.
        <aside className="flex w-72 shrink-0 flex-col border-r border-separator bg-sidebar/60">
          <DepthRail
            layout={layout}
            layers={layers}
            nodeStates={nodeStates}
            layerProgress={railProgress}
            activeNode={activeNode}
            onSelectNode={selectNode}
            onSelectLayer={jumpToLayer}
            notes={railNotes}
            layerNotes={overlay?.layers ?? null}
          />
          <KeyHints second="nodes" stream={stream} />
        </aside>
      )}
      <div className="relative flex min-w-0 flex-1 flex-col">
        {stream.banners}
        <div className="min-h-0 flex-1">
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
    case "layer":
      return LAYER_ROW_HEIGHT;
    case "module":
      return MODULE_ROW_HEIGHT;
    case "node":
      return NODE_ROW_HEIGHT;
    default:
      return OVERLAY_ROW_ESTIMATE[own.type];
  }
}
