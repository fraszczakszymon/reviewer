/**
 * The ordering run's rows in the Layers stream (tickets 26–29): the summary card that
 * opens the view, a layer's narrative under its header and its transition note after it (LLM
 * order), and a node's notes under its label: its explanation and earlier answers about it.
 */
import clsx from "clsx";
import type {
  FollowUp,
  FollowUpTarget,
  OrderingLayer,
  OrderingNode,
  PrOrdering,
  RepositoryId,
} from "../../lib/core";
import { MODEL_NAMES } from "../llm/format";
import { revisionLabel } from "./format";
import {
  AnswerNote,
  Expandable,
  ExplanationNote,
  LookClosely,
  Sparkle,
} from "./notes";

/** An ordering as the stream shows it, with what the reviewer can do with it. */
export interface OrderingOverlay {
  repositoryId: RepositoryId;
  number: number;
  ordering: PrOrdering;
  /** In LLM order: per layer of the shown structure, the ordering layer it is. Else null. */
  layers: OrderingLayer[] | null;
  /** Node id → what the ordering says about it. */
  nodes: Map<string, OrderingNode>;
  /** Answers about nodes, by node id. */
  nodeAnswers: Map<string, FollowUp[]>;
  /** Answers about layers, by title (shown at the layer in LLM order). */
  layerAnswers: Map<string, FollowUp[]>;
  onDismiss: (nodeId: string, dismissed: boolean) => void;
  onDeleteAnswer: (followup: FollowUp) => void;
}

/** The layers that show at a layer of the stream in the current order. */
function shownLayerTitles(overlay: OrderingOverlay): Set<string> {
  return new Set(overlay.layers?.map((layer) => layer.title) ?? []);
}

/** Does a node get a notes row: an explanation shown, earlier answers, or (whole-file nodes,
 * which have no label) a flag. */
export function nodeHasNotes(overlay: OrderingOverlay, nodeId: string, labelled: boolean): boolean {
  const note = overlay.nodes.get(nodeId);
  return (
    (!!note?.explanation && !note.explanationDismissed) ||
    (overlay.nodeAnswers.get(nodeId)?.length ?? 0) > 0 ||
    (!labelled && !!note?.lookClosely)
  );
}

/** Does a layer (LLM order) get an intro row: a narrative or earlier answers. */
export function layerHasIntro(overlay: OrderingOverlay, layer: OrderingLayer): boolean {
  return !!layer.narrative || (overlay.layerAnswers.get(layer.title)?.length ?? 0) > 0;
}

function Answers({
  overlay,
  answers,
  withContext,
}: {
  overlay: OrderingOverlay;
  answers: FollowUp[];
  withContext?: boolean;
}) {
  return (
    <>
      {answers.map((followup) => (
        <AnswerNote
          key={followup.id}
          followup={followup}
          context={withContext ? contextOf(followup.target) : undefined}
          onDelete={() => overlay.onDeleteAnswer(followup)}
        />
      ))}
    </>
  );
}

function contextOf(target: FollowUpTarget): string | undefined {
  if (target.kind === "layer") return `About the layer “${target.title}”`;
  if (target.kind === "node") return `About ${target.id}`;
  return undefined;
}

/**
 * The card that opens the view: the PR's summary, and earlier answers about the whole PR (or
 * about a layer or node this order doesn't show). Follow-up questions can no longer be asked
 * from the UI (removed 2026-11-12); answers asked before still show and can be deleted.
 */
export function SummaryCard({ overlay }: { overlay: OrderingOverlay }) {
  const { ordering } = overlay;
  const layerTitles = shownLayerTitles(overlay);
  const placedNodes = new Set(
    ordering.layers.flatMap((layer) => layer.nodes.map((node) => node.nodeId)),
  );
  // Questions about the PR, and those whose layer or node isn't shown in this order.
  const answers = ordering.followups.filter(
    (followup) =>
      followup.target.kind === "pr" ||
      (followup.target.kind === "layer" && !layerTitles.has(followup.target.title)) ||
      (followup.target.kind === "node" && !placedNodes.has(followup.target.id)),
  );
  return (
    <div className="px-4 pb-1 pt-3">
      <section
        aria-label="Summary"
        className="rounded-lg border border-accent/25 bg-accent/[0.05] px-4 py-3"
      >
        <div className="flex flex-wrap items-center gap-2">
          <Sparkle />
          <h2 className="text-sm font-semibold">Summary</h2>
          {ordering.stale && (
            <span
              className="rounded bg-warning/15 px-1.5 py-px text-xs font-medium text-warning"
              title="Generated for an earlier revision"
            >
              Generated for <span className="font-mono">{revisionLabel(ordering)}</span>
            </span>
          )}
          <span className="text-xs text-subtle">
            {MODEL_NAMES[ordering.run.model] ?? ordering.run.model}
          </span>
        </div>
        <p className="selectable mt-1.5 whitespace-pre-line text-base">{ordering.summary}</p>
        {(ordering.unknownIds.length > 0 || ordering.unplacedByModel.length > 0) && (
          <p className="mt-1.5 text-xs text-subtle">
            {ordering.unplacedByModel.length > 0 &&
              `The model left ${ordering.unplacedByModel.length} ${ordering.unplacedByModel.length === 1 ? "change" : "changes"} out: ${ordering.unplacedByModel.length === 1 ? "it's" : "they're"} in Unplaced. `}
            {ordering.unknownIds.length > 0 &&
              `${ordering.unknownIds.length} unknown ${ordering.unknownIds.length === 1 ? "id was" : "ids were"} ignored.`}
          </p>
        )}
        {answers.length > 0 && (
          <div className="mt-2 space-y-2">
            <Answers overlay={overlay} answers={answers} withContext />
          </div>
        )}
      </section>
    </div>
  );
}

/** A layer's narrative under its header (LLM order), and earlier answers about the layer. */
export function LayerIntro({
  overlay,
  layer,
}: {
  overlay: OrderingOverlay;
  layer: OrderingLayer;
}) {
  const answers = overlay.layerAnswers.get(layer.title) ?? [];
  const aside = layer.kind !== "placed";
  return (
    <div className="px-5 pb-1 pt-1.5">
      {layer.narrative && (
        <div className="flex items-start gap-2">
          <Sparkle className={clsx("mt-px", aside && "text-subtle")} />
          <Expandable
            text={layer.narrative}
            lines={2}
            className={clsx("min-w-0 flex-1 text-sm", aside ? "text-subtle" : "text-muted")}
          />
        </div>
      )}
      {answers.length > 0 && (
        <div className="mt-1.5 space-y-2">
          <Answers overlay={overlay} answers={answers} />
        </div>
      )}
    </div>
  );
}

/** How a layer leads into the next one, after its last file. */
export function TransitionNote({ layer }: { layer: OrderingLayer }) {
  if (!layer.transition) return null;
  return (
    <div className="flex items-start gap-1.5 px-5 pb-1 pt-2 text-sm italic text-muted">
      <span aria-hidden="true" className="not-italic text-accent">
        ↳
      </span>
      <Expandable text={layer.transition} lines={2} className="min-w-0 flex-1" />
    </div>
  );
}

/**
 * A node's notes inside its file's card: its flag (whole-file nodes, whose file header is their
 * label), its explanation and earlier answers about it.
 */
export function NodeNotes({
  overlay,
  nodeId,
  labelled,
}: {
  overlay: OrderingOverlay;
  nodeId: string;
  labelled: boolean;
}) {
  const note = overlay.nodes.get(nodeId);
  const answers = overlay.nodeAnswers.get(nodeId) ?? [];
  return (
    <div className="px-4">
      <div className="space-y-1.5 border-x border-separator bg-surface px-3 py-1.5">
        {!labelled && note?.lookClosely && (
          <div className="flex items-center gap-2">
            <LookClosely reason={note.lookClosely} />
          </div>
        )}
        {note?.explanation && !note.explanationDismissed && (
          <ExplanationNote
            text={note.explanation}
            onDismiss={() => overlay.onDismiss(nodeId, true)}
          />
        )}
        <Answers overlay={overlay} answers={answers} />
      </div>
    </div>
  );
}
