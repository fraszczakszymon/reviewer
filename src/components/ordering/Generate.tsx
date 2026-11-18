/**
 * Generate (ticket 26): the only way an ordering run starts. Clicking it asks the core for an
 * estimate (the free token-counting endpoint), shows it ("~48k tokens · ≈ $0.29 on Claude Opus
 * 5.5") with Run and Cancel, and runs only on Run. With an ordering, the same dropdown is where
 * its cost lives: the last run's tokens, duration and cost, and what the PR's LLM calls cost so
 * far (ticket 30); nothing else in the PR shows them. It needs an Anthropic key, and shows only
 * with one saved (`../llm/keyState.ts`): the click is what reads the key, so macOS's Keychain
 * prompt (if any) comes then, never on opening the PR. It needs a connection too. While the run is in flight (one request,
 * no streaming) the button spins; the run belongs to the PR (see `store.ts`), so leaving the
 * view doesn't lose it and a second click can't pay twice.
 */
import { SparklesFillIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  core,
  errorMessage,
  type LlmCall,
  type OrderingCostEstimate,
  type RepositoryId,
  type UsageTotals,
} from "../../lib/core";
import { costDetailLines } from "../llm/CostBadge";
import { MODEL_NAMES, formatCost, formatTokens } from "../llm/format";
import { Button, focusRing } from "../ui";
import { Sparkle, Spinner, callBadgeData } from "./notes";
import { usePrLlmCost } from "./PrLlmCost";
import { reloadLlmKeySet } from "../llm/keyState";
import { startOrderingRun, useOrderingRun } from "./store";

type Flow =
  | { state: "estimating"; anchor: DOMRect }
  | { state: "ready"; anchor: DOMRect; estimate: OrderingCostEstimate }
  | { state: "error"; anchor: DOMRect; message: string };

export interface GenerateFlow {
  running: boolean;
  /** Why Generate can't be used now; null when it can. */
  disabledReason: string | null;
  /** Shows the estimate next to `anchor`, with Run and Cancel. */
  request: (anchor: HTMLElement) => void;
  /** The estimate popover, while open. */
  popover: React.ReactNode;
}

export function useGenerate({
  repositoryId,
  repositoryName,
  number,
  lastRun,
  ready,
  keySet,
  offline,
}: {
  repositoryId: RepositoryId;
  /** `owner/name`, for the PR's LLM cost; null while unknown. */
  repositoryName: string | null;
  number: number;
  /** The run behind the current ordering; null before the first one. */
  lastRun: LlmCall | null;
  /** The structure is laid out. */
  ready: boolean;
  keySet: boolean | null;
  offline: boolean;
}): GenerateFlow {
  const { running } = useOrderingRun(repositoryId, number);
  const prCost = usePrLlmCost(repositoryName, number);
  const [flow, setFlow] = useState<Flow | null>(null);
  const attempt = useRef(0);

  const disabledReason = running
    ? "An ordering run is in progress."
    : keySet === false
      ? "Add an Anthropic API key in Settings › LLM to generate an ordering."
      : keySet === null
        ? "Checking for an Anthropic API key…"
        : offline
          ? "Offline: ordering runs need the Anthropic API."
          : !ready
            ? "The changes are still being laid out."
            : null;

  const request = useCallback(
    (anchor: HTMLElement) => {
      if (disabledReason) return;
      const rect = anchor.getBoundingClientRect();
      const mine = ++attempt.current;
      setFlow({ state: "estimating", anchor: rect });
      core.estimateOrdering(repositoryId, number).then(
        (estimate) =>
          mine === attempt.current && setFlow({ state: "ready", anchor: rect, estimate }),
        (error) => {
          if (mine === attempt.current) {
            setFlow({ state: "error", anchor: rect, message: errorMessage(error) });
          }
          // Reading the key may have found it gone (removed in Keychain Access).
          reloadLlmKeySet();
        },
      );
    },
    [disabledReason, repositoryId, number],
  );

  const close = useCallback(() => {
    attempt.current++;
    setFlow(null);
  }, []);
  const run = useCallback(() => {
    close();
    void startOrderingRun(repositoryId, number);
  }, [close, repositoryId, number]);

  const popover = flow ? (
    <EstimatePopover flow={flow} lastRun={lastRun} prCost={prCost} onRun={run} onClose={close} />
  ) : null;
  return { running, disabledReason, request, popover };
}

/** The toolbar's Generate (or Regenerate) button; nothing without a key saved. */
export function GenerateButton({
  flow,
  hasOrdering,
  keySet,
}: {
  flow: GenerateFlow;
  hasOrdering: boolean;
  keySet: boolean | null;
}) {
  if (keySet !== true && !flow.running) return null;
  return (
    <span className="flex shrink-0 items-center gap-1.5">
      <button
        type="button"
        disabled={flow.disabledReason !== null}
        title={
          flow.disabledReason ??
          (hasOrdering
            ? "Generate a new ordering for this revision. Shows the cost first."
            : "Annotate the flow with Claude: a summary, explanations and look-closely flags. Shows the cost first.")
        }
        className={clsx(
          "inline-flex h-6 shrink-0 items-center gap-1.5 rounded-md border px-2 text-xs font-medium transition-colors",
          "border-accent/30 bg-accent/[0.08] text-accent hover:bg-accent/15",
          "disabled:border-separator disabled:bg-transparent disabled:text-subtle disabled:hover:bg-transparent",
          flow.running && "disabled:text-accent",
          focusRing,
        )}
        onClick={(event) => flow.request(event.currentTarget)}
      >
        {flow.running ? <Spinner /> : <SparklesFillIcon size={14} />}
        {flow.running ? "Generating…" : hasOrdering ? "Regenerate" : "Generate"}
      </button>
    </span>
  );
}

const WIDTH = 320;

function EstimatePopover({
  flow,
  lastRun,
  prCost,
  onRun,
  onClose,
}: {
  flow: Flow;
  lastRun: LlmCall | null;
  prCost: UsageTotals | null;
  onRun: () => void;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState(flow.anchor.bottom + 6);
  useLayoutEffect(() => {
    const height = ref.current?.offsetHeight ?? 0;
    setTop(Math.max(8, Math.min(flow.anchor.bottom + 6, window.innerHeight - height - 8)));
  }, [flow]);
  const left = Math.max(8, Math.min(flow.anchor.right - WIDTH, window.innerWidth - WIDTH - 8));

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        onClose();
      }
    };
    const onPointerDown = (event: PointerEvent) => {
      if (ref.current && !ref.current.contains(event.target as Node)) onClose();
    };
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("pointerdown", onPointerDown, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("pointerdown", onPointerDown, true);
    };
  }, [onClose]);

  return createPortal(
    <div
      ref={ref}
      role="dialog"
      aria-label="Ordering run estimate"
      className="fixed z-50 rounded-lg border border-separator bg-raised p-3 text-sm shadow-[0_8px_24px_rgb(0_0_0/0.18)]"
      style={{ left, top, width: WIDTH }}
    >
      <div className="flex items-center gap-1.5 font-semibold">
        <Sparkle /> Ordering run
      </div>
      {lastRun && (
        <section className="mt-2 border-b border-separator pb-2.5 text-xs text-muted">
          <h3 className="mb-0.5 text-2xs font-semibold uppercase tracking-wide text-subtle">
            Last run · {MODEL_NAMES[lastRun.model] ?? lastRun.model}
          </h3>
          {costDetailLines(callBadgeData(lastRun)).map((line) => (
            <p key={line}>{line}</p>
          ))}
          {prCost && prCost.cost > 0 && (
            <p className="mt-1.5">
              This PR so far:{" "}
              <span className="font-medium text-fg">{formatCost(prCost.cost)}</span> over{" "}
              {prCost.runs} {prCost.runs === 1 ? "call" : "calls"} (ordering runs and follow-ups)
            </p>
          )}
        </section>
      )}
      {lastRun && (
        <h3 className="mt-2.5 text-2xs font-semibold uppercase tracking-wide text-subtle">
          New run
        </h3>
      )}
      {flow.state === "estimating" ? (
        <p className="mt-2 flex items-center gap-2 text-muted">
          <Spinner /> Counting tokens…
        </p>
      ) : flow.state === "error" ? (
        <>
          <p className="selectable mt-2 text-danger">{flow.message}</p>
          <div className="mt-3 flex justify-end">
            <Button onClick={onClose}>Close</Button>
          </div>
        </>
      ) : (
        <>
          <p className="mt-2 text-base">
            ~{formatTokens(flow.estimate.inputTokens)} tokens · ≈{" "}
            <span className="font-semibold">{formatCost(flow.estimate.cost)}</span> on{" "}
            {MODEL_NAMES[flow.estimate.model] ?? flow.estimate.model}
          </p>
          <p className="mt-1 text-xs text-muted">
            {flow.estimate.nodes} {flow.estimate.nodes === 1 ? "change" : "changes"} sent
            {flow.estimate.noiseFiles > 0 &&
              ` · ${flow.estimate.noiseFiles} noise ${flow.estimate.noiseFiles === 1 ? "file" : "files"} left out`}
            . Assumes ~{formatTokens(flow.estimate.assumedOutputTokens)} output tokens; prices as
            of {flow.estimate.pricingDate}.
          </p>
          <p className="mt-1 text-xs text-subtle">
            One request, which can take a minute or two. You can keep reading meanwhile.
          </p>
          <div className="mt-3 flex justify-end gap-2">
            <Button onClick={onClose}>Cancel</Button>
            <Button variant="primary" autoFocus onClick={onRun}>
              Run
            </Button>
          </div>
        </>
      )}
    </div>,
    document.body,
  );
}
