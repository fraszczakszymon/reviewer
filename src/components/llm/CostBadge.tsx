import { formatCost, formatDuration, formatTokens } from "./format";

/** What one LLM call (or the sum of several) used and cost. */
export interface CostBadgeData {
  /** Uncached input tokens. */
  inputTokens: number;
  /** Cache reads. */
  cacheReadTokens: number;
  /** Cache writes (5-minute and 1-hour together). Shown in the tooltip only. */
  cacheWriteTokens?: number;
  outputTokens: number;
  durationMs?: number;
  /** Dollars, as computed when the call finished. */
  cost: number;
  /** The pricing "as of" date the cost was computed with. */
  pricingDate?: string;
}

/**
 * Compact cost line for an LLM run: tokens in / cached / out, duration and cost, with the full
 * breakdown in the tooltip. Reused wherever a run is shown (ordering run, follow-ups, usage).
 */
export function CostBadge({
  data,
  className,
}: {
  data: CostBadgeData;
  className?: string;
}) {
  const parts = [
    `${formatTokens(data.inputTokens)} in`,
    `${formatTokens(data.cacheReadTokens)} cached`,
    `${formatTokens(data.outputTokens)} out`,
  ];
  if (data.durationMs !== undefined)
    parts.push(formatDuration(data.durationMs));
  const title = [
    `Input (uncached): ${data.inputTokens.toLocaleString()} tokens`,
    `Cache reads: ${data.cacheReadTokens.toLocaleString()} tokens`,
    data.cacheWriteTokens !== undefined
      ? `Cache writes: ${data.cacheWriteTokens.toLocaleString()} tokens`
      : null,
    `Output: ${data.outputTokens.toLocaleString()} tokens`,
    data.durationMs !== undefined
      ? `Duration: ${formatDuration(data.durationMs)}`
      : null,
    `Cost: ${formatCost(data.cost)}${
      data.pricingDate ? ` (prices as of ${data.pricingDate})` : ""
    }`,
  ]
    .filter(Boolean)
    .join("\n");
  return (
    <span
      title={title}
      className={`inline-flex items-center gap-1.5 whitespace-nowrap rounded bg-fg/[0.06] px-1.5 py-px text-xs text-muted ${className ?? ""}`}
    >
      <span>{parts.join(" · ")}</span>
      <span className="font-medium text-fg">{formatCost(data.cost)}</span>
    </span>
  );
}
