/**
 * How an ordering run reads in the Layers view (tickets 26–29): the summary card, layer
 * narratives and transition notes, explanations and look-closely flags, and follow-up answers
 * asked before Ask was removed from the UI (2026-11-12).
 *
 * Everything the model wrote is a soft blue note marked ✦: never a thread (no author, no reply)
 * and never a draft (nothing is sent to GitHub). Explanations can be dismissed; answers carry
 * their own cost badge and can be removed.
 */
import { XIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { useEffect, useRef, useState, type ReactNode } from "react";
import type { FollowUp, LlmCall } from "../../lib/core";
import "../conversation/conversation.css";
import { Markdown } from "../conversation/Markdown";
import { CostBadge, type CostBadgeData } from "../llm/CostBadge";
import { focusRing } from "../ui";

/** The mark of everything the model wrote. */
export function Sparkle({ className }: { className?: string }) {
  return (
    <span aria-hidden="true" className={clsx("shrink-0 text-accent", className)}>
      ✦
    </span>
  );
}

export function callBadgeData(call: LlmCall): CostBadgeData {
  return {
    inputTokens: call.inputTokens,
    cacheReadTokens: call.cacheReadTokens,
    cacheWriteTokens: call.cacheWrite5mTokens + call.cacheWrite1hTokens,
    outputTokens: call.outputTokens,
    durationMs: call.durationMs,
    cost: call.cost,
    pricingDate: call.pricingDate,
  };
}

/** "⚠ Look closely: reason". */
export function LookClosely({ reason, className }: { reason: string; className?: string }) {
  return (
    <span
      title={`Look closely: ${reason}`}
      className={clsx(
        "inline-flex min-w-0 items-center gap-1 whitespace-nowrap text-xs font-medium text-danger",
        className,
      )}
    >
      <span aria-hidden="true">⚠</span>
      <span className="truncate">{reason}</span>
    </span>
  );
}

/** Text clamped to a few lines, expanded by a click. */
export function Expandable({
  text,
  lines,
  className,
}: {
  text: string;
  lines: 1 | 2 | 3 | 4;
  className?: string;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLParagraphElement>(null);
  const [clamped, setClamped] = useState(false);
  useEffect(() => {
    const element = ref.current;
    if (element && !open) setClamped(element.scrollHeight > element.clientHeight + 1);
  }, [text, open]);
  return (
    <p
      ref={ref}
      title={clamped && !open ? "Click to read all" : undefined}
      className={clsx(
        "selectable whitespace-pre-line",
        !open &&
          (lines === 1
            ? "line-clamp-1"
            : lines === 2
              ? "line-clamp-2"
              : lines === 3
                ? "line-clamp-3"
                : "line-clamp-4"),
        (clamped || open) && "cursor-pointer",
        className,
      )}
      onClick={() => (clamped || open) && window.getSelection()?.isCollapsed && setOpen(!open)}
    >
      {text}
    </p>
  );
}

/** The soft blue frame of a note. */
function NoteFrame({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <div
      className={clsx(
        "rounded-md border border-accent/20 bg-accent/[0.05] px-3 py-2 text-sm",
        className,
      )}
    >
      {children}
    </div>
  );
}

function CloseButton({ label, onClick }: { label: string; onClick: () => void }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      className={clsx(
        "ml-auto inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-subtle hover:bg-fg/10 hover:text-fg",
        focusRing,
      )}
      onClick={onClick}
    >
      <XIcon size={12} />
    </button>
  );
}

/** A node's explanation from the ordering run. */
export function ExplanationNote({ text, onDismiss }: { text: string; onDismiss: () => void }) {
  return (
    <NoteFrame>
      <div className="flex items-start gap-2">
        <Sparkle className="mt-px" />
        <div className="min-w-0 flex-1">
          <div className="mb-0.5 text-2xs font-semibold uppercase tracking-wide text-accent/80">
            Explanation
          </div>
          <Expandable text={text} lines={4} className="text-fg" />
        </div>
        <CloseButton label="Dismiss the explanation" onClick={onDismiss} />
      </div>
    </NoteFrame>
  );
}

/** An answer to a follow-up question, with what it cost. */
export function AnswerNote({
  followup,
  context,
  onDelete,
}: {
  followup: FollowUp;
  /** Where it was asked, when that isn't where it's shown ("About the layer Pay"). */
  context?: string;
  onDelete: () => void;
}) {
  return (
    <NoteFrame>
      <div className="flex items-start gap-2">
        <Sparkle className="mt-px" />
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
            <span className="selectable min-w-0 font-medium text-fg">
              {context && <span className="font-normal text-muted">{context} · </span>}
              {followup.question}
            </span>
            <CostBadge data={callBadgeData(followup.call)} />
          </div>
          <div className="mt-1 text-fg">
            <Markdown>{followup.answer}</Markdown>
          </div>
        </div>
        <CloseButton label="Remove this answer" onClick={onDelete} />
      </div>
    </NoteFrame>
  );
}

export function Spinner({ className }: { className?: string }) {
  return (
    <span
      aria-hidden="true"
      className={clsx(
        "inline-block h-3 w-3 shrink-0 animate-spin rounded-full border-[1.5px] border-current border-r-transparent",
        className,
      )}
    />
  );
}
