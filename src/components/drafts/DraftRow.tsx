/**
 * Drafts in the diff stream: the `draft` row (a saved draft, the comment box, or the marker for
 * drafts on lines an applied block hides), the comment gutter of line rows, and the file
 * header's comment button. Drafts read as drafts: a dashed border and a "Draft" label, unlike
 * published threads.
 */
import clsx from "clsx";
import { CommentIcon, PlusIcon } from "@primer/octicons-react";
import { useEffect, useState, type ReactNode } from "react";
import { errorMessage, type Draft } from "../../lib/core";
import { Markdown } from "../conversation/Markdown";
import { NeedsTriageBadge, PrCommentBadge } from "../triage/TriageButtons";
import type { Row } from "../diff/model";
import type { RowContext } from "../diff/rows";
import { Composer, FileCommentNote } from "./Composer";
import { ImportedBadge } from "./ImportedBadge";
import { describeTarget, draftLocation, shortHead } from "./format";
import type { ComposerState } from "./layout";
import { composerKey, editKey, isSelected, type RowComments } from "./useComments";

type DraftRowData = Extract<Row, { type: "draft" }>;
type LineRow = Extract<Row, { type: "line" }>;

/** A body row of a file card (as in `rows.tsx`). */
function Card({ children }: { children: ReactNode }) {
  return (
    <div className="px-4">
      <div className="border-x border-separator">{children}</div>
    </div>
  );
}

export function DraftRowView({ row, context }: { row: DraftRowData; context: RowContext }) {
  const comments = context.comments;
  if (!comments) return null;
  const { item } = row;
  return (
    <Card>
      <div className="py-1.5 pl-[3.25rem] pr-3">
        {item.kind === "composer" ? (
          <NewDraftBox composer={item.composer} comments={comments} />
        ) : item.kind === "hidden" ? (
          <HiddenDrafts drafts={item.drafts} />
        ) : comments.editing === item.draft.id ? (
          <Composer
            title={`Edit draft · ${draftLocation(item.draft)}`}
            textKey={editKey(item.draft.id)}
            texts={comments.texts}
            initial={item.draft.body}
            outsideDiff={item.draft.outsideDiff}
            saveLabel="Update draft"
            onSave={(body) => comments.onUpdate(item.draft.id, body)}
            onCancel={() => {
              comments.texts.delete(editKey(item.draft.id));
              comments.onEdit(null);
            }}
          />
        ) : (
          <DraftCard
            draft={item.draft}
            stale={item.stale}
            flash={comments.flash === item.draft.id}
            onEdit={() => comments.onEdit(item.draft.id)}
            onDelete={() => comments.onDelete(item.draft.id)}
          />
        )}
      </div>
    </Card>
  );
}

function NewDraftBox({ composer, comments }: { composer: ComposerState; comments: RowComments }) {
  return (
    <Composer
      key={composerKey(composer)}
      title={`New draft on ${describeTarget(composer.target)}`}
      textKey={composerKey(composer)}
      texts={comments.texts}
      outsideDiff={composer.outsideDiff}
      suggestionLines={composer.suggestionLines}
      focusSerial={composer.serial}
      saveLabel="Save draft"
      onSave={(body) => comments.onSave(composer, body)}
      onCancel={comments.onCancel}
    />
  );
}

/** A saved draft: label, where it sits, its markdown, and edit and delete. */
export function DraftCard({
  draft,
  stale = false,
  flash = false,
  compact = false,
  onEdit,
  onDelete,
  extra,
}: {
  draft: Draft;
  /** Written on another revision than the one shown. */
  stale?: boolean;
  flash?: boolean;
  /** In the drafts panel: the location leads, the body is clamped. */
  compact?: boolean;
  onEdit: () => void;
  onDelete: () => Promise<void>;
  extra?: ReactNode;
}) {
  const [confirming, setConfirming] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!confirming) return;
    const timer = window.setTimeout(() => setConfirming(false), 3000);
    return () => window.clearTimeout(timer);
  }, [confirming]);

  const remove = () => {
    if (!confirming) {
      setConfirming(true);
      return;
    }
    setConfirming(false);
    onDelete().catch((failure) => setError(errorMessage(failure)));
  };

  return (
    <div
      data-draft-id={draft.id}
      className={clsx(
        "rounded-md border border-dashed border-accent/60 bg-accent/[0.04] transition-shadow",
        flash && "ring-2 ring-accent/70",
      )}
    >
      <div className="flex min-h-7 flex-wrap items-center gap-x-2 gap-y-1 px-2 py-1 text-xs">
        <span className="rounded border border-dashed border-accent/70 px-1 text-2xs font-semibold uppercase tracking-wide text-accent">
          Draft
        </span>
        <span className="font-medium text-muted">{draftLocation(draft)}</span>
        {draft.kind === "suggestion" && (
          <span className="rounded bg-success/15 px-1.5 py-px text-2xs font-medium text-success">
            Suggestion
          </span>
        )}
        {draft.outsideDiff && !draft.general && <FileCommentNote />}
        {draft.imported && <ImportedBadge />}
        {draft.needsTriage ? (
          <NeedsTriageBadge draft={draft} />
        ) : draft.general ? (
          <PrCommentBadge draft={draft} />
        ) : (
          stale && (
            <span
              className="rounded bg-warning/15 px-1.5 py-px text-2xs font-medium text-warning"
              title="Written on another revision than the one shown."
            >
              Written on {shortHead(draft.headOid)}
            </span>
          )
        )}
        {extra}
        <span className="ml-auto flex shrink-0 items-center gap-0.5">
          <CardButton onClick={onEdit}>Edit</CardButton>
          <CardButton destructive danger={confirming} onClick={remove}>
            {confirming ? "Delete?" : "Delete"}
          </CardButton>
        </span>
      </div>
      {compact && draft.quote.length > 0 && (
        <pre className="selectable mx-2 mb-1 overflow-hidden rounded bg-fg/[0.04] px-2 py-1 font-mono text-[11px] leading-4 text-muted">
          {draft.quote.slice(0, 3).join("\n")}
          {draft.quote.length > 3 ? "\n…" : ""}
        </pre>
      )}
      <div className={clsx("px-3 pb-2 text-sm", compact && "max-h-40 overflow-hidden")}>
        <Markdown>{draft.body}</Markdown>
      </div>
      {error && <p className="selectable px-3 pb-2 text-xs text-danger">{error}</p>}
    </div>
  );
}

function CardButton({
  danger = false,
  destructive = false,
  onClick,
  children,
}: {
  /** Armed: the next click deletes. */
  danger?: boolean;
  /** It deletes: red. */
  destructive?: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={(event) => {
        event.stopPropagation();
        onClick();
      }}
      className={clsx(
        "h-6 rounded px-1.5 text-xs font-medium",
        danger
          ? "bg-danger/15 text-danger"
          : destructive
            ? "text-danger hover:bg-danger/10"
            : "text-muted hover:bg-fg/10 hover:text-fg",
      )}
    >
      {children}
    </button>
  );
}

/** Drafts on removed lines of an applied block: the lines are hidden, the drafts aren't lost. */
function HiddenDrafts({ drafts }: { drafts: Draft[] }) {
  const lines = drafts.map((draft) => draftLocation(draft).toLowerCase()).join(", ");
  return (
    <div
      className="flex items-center gap-2 rounded-md border border-dashed border-accent/60 bg-accent/[0.04] px-2 py-1 text-xs text-muted"
      title={`On ${lines}, which this applied hunk hides. Hold ⌥ to show them.`}
    >
      <CommentIcon size={12} className="text-accent" />
      <span>
        {drafts.length === 1 ? "1 draft" : `${drafts.length} drafts`} on removed lines hidden
        here
      </span>
      <span className="ml-auto text-subtle">hold ⌥ to show</span>
    </div>
  );
}

/**
 * In a line row's number gutter: selecting lines (click, shift-click, drag) and the "+" that
 * opens the comment box (drag it to take in several lines). The row must be `relative` and a
 * `group/line`.
 */
export function CommentGutter({ row, comments }: { row: LineRow; comments: RowComments }) {
  const selected = isSelected(comments.selection, row);
  return (
    <>
      {selected && (
        <span
          aria-hidden="true"
          className="pointer-events-none absolute inset-0 bg-accent/[0.12] shadow-[inset_2px_0_0_rgb(var(--accent))]"
        />
      )}
      <span
        aria-hidden="true"
        className="absolute inset-y-0 left-0 w-[88px] cursor-pointer"
        title="Select this line (shift-click or drag for a range, then c to comment)"
        onMouseDown={(event) => comments.onNumberDown(row, event, false)}
        onMouseEnter={() => comments.onNumberEnter(row)}
      />
      <button
        type="button"
        aria-label="Comment on this line"
        title="Comment (c)"
        className="absolute left-[85px] top-0 z-[1] flex h-5 w-5 items-center justify-center rounded bg-accent text-on-accent opacity-0 shadow-sm transition-opacity focus-visible:opacity-100 group-hover/line:opacity-100"
        onMouseDown={(event) => comments.onNumberDown(row, event, true)}
        onMouseEnter={() => comments.onNumberEnter(row)}
        onClick={(event) => {
          // From the keyboard (no pointer press came first).
          if (event.detail === 0) comments.onComment(row);
        }}
      >
        <PlusIcon size={12} />
      </button>
    </>
  );
}

/**
 * The file header's comment button, with the file's draft count. A collapsed file (by hand, or
 * fully applied) hides its drafts, so its header says "N drafts" in words.
 */
export function FileCommentButton({
  file,
  comments,
  collapsed = false,
}: {
  file: number;
  comments: RowComments;
  collapsed?: boolean;
}) {
  const count = comments.fileDrafts[file] ?? 0;
  return (
    <button
      type="button"
      title={
        count > 0
          ? `Comment on this file · ${count} ${count === 1 ? "draft" : "drafts"} in it`
          : "Comment on this file"
      }
      aria-label="Comment on this file"
      className={clsx(
        "inline-flex h-6 shrink-0 items-center gap-1 rounded px-1.5 text-xs font-medium hover:bg-fg/10 hover:text-fg",
        count > 0 ? "text-accent" : "text-muted",
      )}
      onClick={(event) => {
        event.stopPropagation();
        comments.onFileComment(file);
      }}
    >
      <CommentIcon size={13} />
      {count > 0 && (
        <span className="tabular-nums">
          {collapsed ? `${count} ${count === 1 ? "draft" : "drafts"}` : count}
        </span>
      )}
    </button>
  );
}
