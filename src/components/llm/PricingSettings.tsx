/**
 * Settings › Pricing: the per-model price table ($ per million tokens) with its "as of" date.
 * Cells are editable; edits apply to later runs only (past runs keep the cost they were computed
 * with). "Reset to bundled" drops the edits.
 */
import { useEffect, useState } from "react";
import {
  core,
  errorMessage,
  type PriceRates,
  type PricingTable,
  type PricingView,
} from "../../lib/core";
import { Badge, Button } from "../ui";
import { MODEL_NAMES } from "./format";

const COLUMNS: { field: keyof PriceRates; label: string }[] = [
  { field: "input", label: "Input" },
  { field: "output", label: "Output" },
  { field: "cache_read", label: "Cache read" },
  { field: "cache_write_5m", label: "Cache write 5m" },
  { field: "cache_write_1h", label: "Cache write 1h" },
];

function today(): string {
  const now = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
}

export function PricingSection() {
  const [view, setView] = useState<PricingView | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    core.llmPricing().then(setView, (e) => setError(errorMessage(e)));
  }, []);

  const edit = (modelId: string, field: keyof PriceRates, value: number) => {
    if (!view) return;
    const model = view.table.models[modelId];
    if (!model || model.rates[field] === value) return;
    const table: PricingTable = {
      ...view.table,
      as_of: today(),
      models: {
        ...view.table.models,
        [modelId]: { ...model, rates: { ...model.rates, [field]: value } },
      },
    };
    setError(null);
    core.setLlmPricing(table).then(setView, (e) => setError(errorMessage(e)));
  };

  const reset = () => {
    setError(null);
    core.resetLlmPricing().then(setView, (e) => setError(errorMessage(e)));
  };

  return (
    <section aria-labelledby="llm-pricing">
      <h2 id="llm-pricing" className="text-lg font-semibold">
        Pricing
      </h2>
      <p className="mt-1 max-w-3xl text-muted">
        Dollars per million tokens, used to compute what each run cost. Edit a
        price when Anthropic's change; edits apply to later runs only, and every
        run keeps the cost and pricing date it was computed with.
      </p>
      {error && <p className="selectable mt-2 text-danger">{error}</p>}
      {view && (
        <>
          <div className="mt-3 flex items-center gap-2 text-sm">
            <span className="text-muted">As of {view.table.as_of}</span>
            {view.overridden ? (
              <Badge tone="warning">Edited</Badge>
            ) : (
              <Badge>Bundled</Badge>
            )}
            <Button
              className="ml-auto"
              disabled={!view.overridden}
              onClick={reset}
            >
              Reset to bundled ({view.bundledAsOf})
            </Button>
          </div>
          <div className="mt-2 overflow-hidden rounded-lg border border-separator">
            <table className="w-full border-collapse text-left text-sm">
              <thead className="bg-surface text-xs text-muted">
                <tr>
                  <th scope="col" className="px-3 py-2 font-medium">
                    Model
                  </th>
                  {COLUMNS.map((column) => (
                    <th
                      key={column.field}
                      scope="col"
                      className="px-3 py-2 font-medium"
                    >
                      {column.label}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody className="divide-y divide-separator">
                {Object.entries(view.table.models).map(([modelId, model]) => (
                  <tr key={modelId}>
                    <th scope="row" className="px-3 py-2 text-left font-normal">
                      {MODEL_NAMES[modelId] ?? modelId}
                      {model.long_prompt && (
                        <div className="text-xs text-subtle">
                          Above{" "}
                          {model.long_prompt.threshold_tokens.toLocaleString()}{" "}
                          prompt tokens: ${model.long_prompt.rates.input} in / $
                          {model.long_prompt.rates.output} out (not editable
                          here)
                        </div>
                      )}
                    </th>
                    {COLUMNS.map((column) => (
                      <td key={column.field} className="px-3 py-1.5">
                        <PriceCell
                          label={`${MODEL_NAMES[modelId] ?? modelId} ${column.label}`}
                          value={model.rates[column.field]}
                          onCommit={(value) =>
                            edit(modelId, column.field, value)
                          }
                        />
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}
    </section>
  );
}

function PriceCell({
  label,
  value,
  onCommit,
}: {
  label: string;
  value: number;
  onCommit: (value: number) => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => {
    if (draft === null) return;
    const parsed = Number(draft);
    if (draft.trim() !== "" && Number.isFinite(parsed) && parsed >= 0)
      onCommit(parsed);
    setDraft(null);
  };
  return (
    <label className="flex items-center gap-0.5">
      <span aria-hidden className="text-subtle">
        $
      </span>
      <input
        aria-label={`${label} price per million tokens`}
        inputMode="decimal"
        className="h-7 w-20 rounded-md border border-separator bg-raised px-2 text-sm tabular-nums"
        value={draft ?? String(Number(value.toFixed(4)))}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === "Enter") event.currentTarget.blur();
          if (event.key === "Escape") {
            event.stopPropagation();
            setDraft(null);
            event.currentTarget.blur();
          }
        }}
      />
    </label>
  );
}
