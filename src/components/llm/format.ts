/** Dollars: "$0.0042" for small amounts, "$1.23" otherwise. */
export function formatCost(dollars: number): string {
  if (dollars === 0) return "$0.00";
  if (dollars < 0.01) return `$${dollars.toFixed(4)}`;
  if (dollars < 1) return `$${dollars.toFixed(3)}`;
  return `$${dollars.toFixed(2)}`;
}

/** "950", "12.3k", "1.2M". */
export function formatTokens(tokens: number): string {
  if (tokens < 1000) return String(tokens);
  if (tokens < 1_000_000)
    return `${(tokens / 1000).toFixed(tokens < 10_000 ? 1 : 0)}k`;
  return `${(tokens / 1_000_000).toFixed(2)}M`;
}

/**
 * Every input token of a call (or a sum of calls): uncached, read from the cache and written to
 * it. The API's `input_tokens` is only the uncached part after the last cache breakpoint, so on
 * a cached prompt it is tiny next to the whole input.
 */
export function totalInputTokens(t: {
  inputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens?: number;
}): number {
  return t.inputTokens + t.cacheReadTokens + (t.cacheWriteTokens ?? 0);
}

/** "850 ms", "12.4 s", "2 min 5 s". */
export function formatDuration(ms: number): string {
  if (ms < 1000) return `${ms} ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)} s`;
  const minutes = Math.floor(ms / 60_000);
  return `${minutes} min ${Math.round((ms % 60_000) / 1000)} s`;
}

/** Dollars per million tokens: "$4", "$0.10", "$1.25". */
export function formatPrice(perMillion: number): string {
  return `$${Number.isInteger(perMillion) ? perMillion : Number(perMillion.toFixed(4))}`;
}

export const MODEL_NAMES: Record<string, string> = {
  "claude-opus-5-5": "Claude Opus 5.5",
  "claude-sonnet-5-5": "Claude Sonnet 5.5",
  "claude-haiku-5-5": "Claude Haiku 5.5",
};
