import { useEffect, useState } from "react";
import { core, type UsageTotals } from "../../lib/core";
import { formatCost, formatDuration, formatTokens } from "../llm/format";
import { Badge } from "../ui";
import { useLlmCostVersion } from "./store";

/**
 * The PR header's running LLM cost (ticket 30): every ordering run and follow-up of the PR,
 * failed ones the API billed included. Shown only once something was spent; it updates after
 * each call.
 */
export function PrLlmCost({
  repository,
  number,
}: {
  /** `owner/name`; null while the repository isn't loaded. */
  repository: string | null;
  number: number;
}) {
  const version = useLlmCostVersion();
  const [totals, setTotals] = useState<UsageTotals | null>(null);
  useEffect(() => {
    if (!repository) return;
    let cancelled = false;
    core.prLlmCost(repository, number).then(
      (totals) => !cancelled && setTotals(totals),
      () => !cancelled && setTotals(null),
    );
    return () => {
      cancelled = true;
    };
  }, [repository, number, version]);

  if (!totals || totals.cost <= 0) return null;
  const title = [
    `LLM cost of this PR: ${formatCost(totals.cost)} over ${totals.runs} ${totals.runs === 1 ? "call" : "calls"}`,
    `Input (uncached): ${formatTokens(totals.inputTokens)} tokens`,
    `Cache reads: ${formatTokens(totals.cacheReadTokens)} · writes: ${formatTokens(totals.cacheWriteTokens)}`,
    `Output: ${formatTokens(totals.outputTokens)} tokens`,
    `Time: ${formatDuration(totals.durationMs)}`,
  ].join("\n");
  return (
    <span className="shrink-0" title={title}>
      <Badge className="tabular-nums">
        <span aria-hidden="true" className="text-accent">
          ✦
        </span>
        {formatCost(totals.cost)}
      </Badge>
    </span>
  );
}
