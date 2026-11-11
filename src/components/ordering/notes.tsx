/**
 * How an ordering run reads in the top-to-bottom view (tickets 26–29): the summary card, layer
 * narratives and transition notes, explanations and look-closely flags, follow-up answers and
 * the Ask box.
 *
 * Everything the model wrote is a soft blue note marked ✦: never a thread (no author, no reply)
 * and never a draft (nothing is sent to GitHub). Explanations can be dismissed; answers carry
 * their own cost badge and can be removed.
 */
import { XIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  errorMessage,
  core,
  type FollowUp,
  type FollowUpCostEstimate,
  type FollowUpTarget,
  type LlmCall,
  type RepositoryId,
} from "../../lib/core";
import "../conversation/conversation.css";
import { Markdown } from "../conversation/Markdown";
import { CostBadge, type CostBadgeData } from "../llm/CostBadge";
import { MODEL_NAMES, formatCost, formatTokens } from "../llm/format";
import { Button, Kbd, focusRing } from "../ui";
import { questionDrafts } from "./store";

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

function targetKey(repositoryId: RepositoryId, number: number, target: FollowUpTarget): string {
  const what =
    target.kind === "node" ? `n:${target.id}` : target.kind === "layer" ? `l:${target.title}` : "pr";
  return `${repositoryId}#${number}:${what}`;
}

/** Forgets the unsent question of a target (it was asked). */
export function clearQuestionDraft(
  repositoryId: RepositoryId,
  number: number,
  target: FollowUpTarget,
): void {
  questionDrafts.delete(targetKey(repositoryId, number, target));
}

function estimateText(estimate: FollowUpCostEstimate): { text: string; warn: boolean } {
  const model = MODEL_NAMES[estimate.model] ?? estimate.model;
  const cost = formatCost(estimate.cost);
  return estimate.cacheWarm
    ? {
        text: `≈ ${cost} on ${model}: continues the cached conversation (${formatTokens(estimate.prefixTokens)} tokens read from the cache).`,
        warn: false,
      }
    : {
        text: `≈ ${cost} on ${model}: the cached conversation has expired, so the PR context (${formatTokens(estimate.prefixTokens)} tokens) is sent again.`,
        warn: true,
      };
}

/**
 * The question box: ⌘↵ asks, Esc cancels. It shows what the question will cost first (higher
 * once the cached conversation has expired).
 */
export function AskBox({
  repositoryId,
  number,
  target,
  label,
  pending,
  error,
  onSend,
  onCancel,
}: {
  repositoryId: RepositoryId;
  number: number;
  target: FollowUpTarget;
  /** What it's about: "ShiftCalculator.compute", "the layer Pay", "this PR". */
  label: string;
  pending: boolean;
  error: string | null;
  onSend: (question: string) => void;
  onCancel: () => void;
}) {
  const key = targetKey(repositoryId, number, target);
  const [question, setQuestion] = useState(() => questionDrafts.get(key) ?? "");
  const [estimate, setEstimate] = useState<
    { state: "loading" } | { state: "ready"; estimate: FollowUpCostEstimate } | { state: "error"; message: string }
  >({ state: "loading" });
  const textRef = useRef<HTMLTextAreaElement>(null);
  const targetJson = JSON.stringify(target);

  useEffect(() => {
    textRef.current?.focus();
  }, []);

  // The estimate: token counting, free. Once per box (the question barely moves it).
  useEffect(() => {
    let cancelled = false;
    core
      .estimateFollowup(repositoryId, number, JSON.parse(targetJson) as FollowUpTarget, "")
      .then(
        (estimate) => !cancelled && setEstimate({ state: "ready", estimate }),
        (error) => !cancelled && setEstimate({ state: "error", message: errorMessage(error) }),
      );
    return () => {
      cancelled = true;
    };
  }, [repositoryId, number, targetJson]);

  const update = (text: string) => {
    setQuestion(text);
    if (text) questionDrafts.set(key, text);
    else questionDrafts.delete(key);
  };
  const send = () => {
    if (pending || !question.trim()) return;
    onSend(question.trim());
  };
  const hint = estimate.state === "ready" ? estimateText(estimate.estimate) : null;

  return (
    <NoteFrame className="bg-accent/[0.03]">
      <div
        onKeyDown={(event) => {
          if (event.key === "Enter" && event.metaKey) {
            event.preventDefault();
            event.stopPropagation();
            send();
          } else if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            onCancel();
          }
        }}
      >
        <label className="mb-1 flex items-center gap-1.5 text-xs font-medium text-muted">
          <Sparkle />
          Ask about <span className="min-w-0 truncate font-mono text-fg">{label}</span>
        </label>
        <textarea
          ref={textRef}
          value={question}
          rows={2}
          disabled={pending}
          placeholder="Your question. It continues the ordering run's conversation, with the whole PR in view."
          className={clsx(
            "selectable block w-full resize-y rounded-md border border-separator bg-raised px-2 py-1.5 text-sm text-fg placeholder:text-subtle",
            focusRing,
          )}
          onChange={(event) => update(event.target.value)}
        />
        <div className="mt-1.5 flex flex-wrap items-center gap-2">
          <Button variant="primary" disabled={pending || !question.trim()} onClick={send}>
            {pending ? (
              <>
                <Spinner /> Asking…
              </>
            ) : (
              <>
                Ask
                {estimate.state === "ready" && ` · ≈ ${formatCost(estimate.estimate.cost)}`}
              </>
            )}
          </Button>
          <Button disabled={pending} onClick={onCancel}>
            Cancel
          </Button>
          <span className="flex items-center gap-1 text-xs text-subtle">
            <Kbd>⌘</Kbd>
            <Kbd>↵</Kbd> ask
          </span>
          <span
            className={clsx(
              "min-w-0 flex-1 text-xs",
              hint?.warn ? "font-medium text-warning" : "text-subtle",
            )}
          >
            {estimate.state === "loading"
              ? "Estimating the cost…"
              : estimate.state === "error"
                ? `Couldn't estimate the cost: ${estimate.message}`
                : hint?.text}
          </span>
        </div>
        {error && <p className="selectable mt-1.5 text-xs text-danger">{error}</p>}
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

/** The small "✦ Ask" action on labels, headers and the summary. */
export function AskButton({
  onClick,
  disabledReason,
  className,
}: {
  onClick: () => void;
  /** Why it can't be used now (stale ordering, offline…); null when it can. */
  disabledReason: string | null;
  className?: string;
}) {
  return (
    <button
      type="button"
      disabled={disabledReason !== null}
      title={disabledReason ?? "Ask a follow-up question (continues the ordering run's conversation)"}
      className={clsx(
        "inline-flex h-5 shrink-0 items-center gap-1 rounded px-1.5 text-xs font-medium text-accent hover:bg-accent/10 disabled:text-subtle disabled:hover:bg-transparent",
        focusRing,
        className,
      )}
      onClick={(event) => {
        event.stopPropagation();
        onClick();
      }}
    >
      <span aria-hidden="true">✦</span>
      Ask
    </button>
  );
}
