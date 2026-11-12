/**
 * The ordering run's rows in the Guided stream (tickets 26–29): the summary card that opens
 * the view, and a node's notes under its label: its explanation and earlier answers about it.
 * The run annotates the engine's flow; it never reorders it.
 */
import type {
  FollowUp,
  FollowUpTarget,
  OrderingNode,
  PrOrdering,
  RepositoryId,
} from "../../lib/core";
import { MODEL_NAMES } from "../llm/format";
import { revisionLabel } from "./format";
import { AnswerNote, ExplanationNote, LookClosely, Sparkle } from "./notes";

/** An ordering as the stream shows it, with what the reviewer can do with it. */
export interface OrderingOverlay {
  repositoryId: RepositoryId;
  number: number;
  ordering: PrOrdering;
  /** Node id → what the ordering says about it. */
  nodes: Map<string, OrderingNode>;
  /** Answers about nodes, by node id. */
  nodeAnswers: Map<string, FollowUp[]>;
  onDismiss: (nodeId: string, dismissed: boolean) => void;
  onDeleteAnswer: (followup: FollowUp) => void;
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
  if (target.kind === "layer") return `About “${target.title}”`;
  if (target.kind === "node") return `About ${target.id}`;
  return undefined;
}

/**
 * The card that opens the view: the PR's summary, and earlier answers about the whole PR, a
 * part of it, or a node no longer in the flow. Follow-up questions can no longer be asked from
 * the UI (removed 2026-11-12); answers asked before still show and can be deleted.
 */
/** Answers the summary card shows: about the PR, or about a node the flow no longer has. */
function cardAnswers(overlay: OrderingOverlay) {
  return overlay.ordering.followups.filter(
    (followup) => followup.target.kind !== "node" || !overlay.nodes.has(followup.target.id),
  );
}

/** Whether the summary card has anything to show (an empty run leaves it blank). */
export function summaryHasContent(overlay: OrderingOverlay): boolean {
  return overlay.ordering.summary.trim() !== "" || cardAnswers(overlay).length > 0;
}

export function SummaryCard({ overlay }: { overlay: OrderingOverlay }) {
  const { ordering } = overlay;
  const answers = cardAnswers(overlay);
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
        {ordering.summary.trim() && (
          <p className="selectable mt-1.5 whitespace-pre-line text-base">{ordering.summary}</p>
        )}
        {ordering.unknownIds.length > 0 && (
          <p className="mt-1.5 text-xs text-subtle">
            {`${ordering.unknownIds.length} unknown ${ordering.unknownIds.length === 1 ? "id was" : "ids were"} ignored.`}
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
