import { formatCost, formatDuration, formatTokens, totalInputTokens } from "./format";

/** What one LLM call (or the sum of several) used and cost. */
export interface CostBadgeData {
  /** Uncached input tokens (the API's `input_tokens`). */
  inputTokens: number;
  /** Cache reads. */
  cacheReadTokens: number;
  /** Cache writes (5-minute and 1-hour together). */
  cacheWriteTokens?: number;
  outputTokens: number;
  durationMs?: number;
  /** Dollars, as computed when the call finished. */
  cost: number;
  /** The pricing "as of" date the cost was computed with. */
  pricingDate?: string;
}

/**
 * The full breakdown, one line each: input (with how much came from or went to the cache),
 * output, duration and cost. The badge's tooltip, and the Regenerate dropdown.
 */
export function costDetailLines(data: CostBadgeData): string[] {
  const cache = [
    `${data.inputTokens.toLocaleString()} uncached`,
    data.cacheWriteTokens !== undefined
      ? `${data.cacheWriteTokens.toLocaleString()} written to cache`
      : null,
    `${data.cacheReadTokens.toLocaleString()} read from cache`,
  ]
    .filter(Boolean)
    .join(" · ");
  return [
    `Input: ${totalInputTokens(data).toLocaleString()} tokens (${cache})`,
    `Output: ${data.outputTokens.toLocaleString()} tokens`,
    data.durationMs !== undefined ? `Duration: ${formatDuration(data.durationMs)}` : null,
    `Cost: ${formatCost(data.cost)}${data.pricingDate ? ` (prices as of ${data.pricingDate})` : ""}`,
  ].filter((line): line is string => line !== null);
}

/**
 * Compact cost line for an LLM run: tokens in (all of them, cached or not) and out, duration and
 * cost, with the full breakdown in the tooltip. Used for follow-up answers and on the Usage screen.
 */
export function CostBadge({
  data,
  className,
}: {
  data: CostBadgeData;
  className?: string;
}) {
  const parts = [
    `${formatTokens(totalInputTokens(data))} in`,
    `${formatTokens(data.outputTokens)} out`,
  ];
  if (data.durationMs !== undefined) parts.push(formatDuration(data.durationMs));
  return (
    <span
      title={costDetailLines(data).join("\n")}
      className={`inline-flex items-center gap-1.5 whitespace-nowrap rounded bg-fg/[0.06] px-1.5 py-px text-xs text-muted ${className ?? ""}`}
    >
      <span>{parts.join(" · ")}</span>
      <span className="font-medium text-fg">{formatCost(data.cost)}</span>
    </span>
  );
}
