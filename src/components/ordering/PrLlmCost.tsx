import { useEffect, useState } from "react";
import { core, type UsageTotals } from "../../lib/core";
import { useLlmCostVersion } from "./store";

/**
 * What the PR's LLM calls cost so far (ticket 30): every ordering run and follow-up, failed ones
 * the API billed included; null until loaded or when the repository isn't known. Reloads after
 * each call. Shown in the Regenerate dropdown.
 */
export function usePrLlmCost(repository: string | null, number: number): UsageTotals | null {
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
  return totals;
}
