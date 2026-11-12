/**
 * The Usage screen (ticket 30): what LLM runs have cost. Totals for this month, 7 days and
 * 30 days; breakdowns by day, PR, repository and purpose for the chosen range; recent runs.
 */
import { useEffect, useState } from "react";
import {
  core,
  errorMessage,
  type UsageGroup,
  type UsageReport,
  type UsageRun,
  type UsageTotals,
} from "../../lib/core";
import { Button } from "../ui";
import { CostBadge } from "./CostBadge";
import { MODEL_NAMES, formatCost, formatTokens, totalInputTokens } from "./format";

type RangeId = "month" | "7d" | "30d";

const RANGES: { id: RangeId; label: string }[] = [
  { id: "month", label: "This month" },
  { id: "7d", label: "7 days" },
  { id: "30d", label: "30 days" },
];

const RUNS_SHOWN = 50;
const PURPOSE_LABELS: Record<string, string> = {
  ordering: "Ordering",
  follow_up: "Follow-up",
};

/** [from, to) in unix seconds for a range, ending now. Day ranges are whole local days. */
function rangeBounds(id: RangeId): [number, number] {
  const now = new Date();
  const to = Math.floor(now.getTime() / 1000) + 1;
  const startOfToday = new Date(
    now.getFullYear(),
    now.getMonth(),
    now.getDate(),
  );
  const from =
    id === "month"
      ? new Date(now.getFullYear(), now.getMonth(), 1)
      : new Date(startOfToday.getTime() - (id === "7d" ? 6 : 29) * 86_400_000);
  return [Math.floor(from.getTime() / 1000), to];
}

export function UsageView({
  onClose,
  onOpenSettings,
}: {
  onClose: () => void;
  onOpenSettings: () => void;
}) {
  const [reports, setReports] = useState<Record<RangeId, UsageReport> | null>(
    null,
  );
  const [runs, setRuns] = useState<UsageRun[] | null>(null);
  const [range, setRange] = useState<RangeId>("30d");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    const offset = -new Date().getTimezoneOffset();
    Promise.all(
      RANGES.map(async ({ id }) => {
        const [from, to] = rangeBounds(id);
        return [id, await core.usageReport(from, to, offset)] as const;
      }),
    ).then(
      (entries) =>
        current &&
        setReports(Object.fromEntries(entries) as Record<RangeId, UsageReport>),
      (failure) => current && setError(errorMessage(failure)),
    );
    core.usageRuns(RUNS_SHOWN).then(
      (list) => current && setRuns(list),
      (failure) => current && setError(errorMessage(failure)),
    );
    return () => {
      current = false;
    };
  }, []);

  const empty = runs !== null && runs.length === 0;
  const report = reports?.[range];

  return (
    <div className="flex h-full flex-col">
      <header
        data-tauri-drag-region
        className="flex h-11 shrink-0 items-center gap-2 border-b border-separator px-4"
      >
        <h1 className="text-base font-semibold">Usage</h1>
        <div className="ml-auto flex items-center gap-2">
          <Button onClick={onOpenSettings}>LLM settings and pricing</Button>
          <Button onClick={onClose} title="Close Usage (Esc)">
            Done
          </Button>
        </div>
      </header>

      <div className="flex-1 overflow-y-auto">
        <div className="mx-auto max-w-5xl space-y-8 px-6 py-5">
          {error && <p className="selectable text-danger">{error}</p>}
          {!reports || !runs ? (
            !error && <p className="text-muted">Loading…</p>
          ) : empty ? (
            <div className="rounded-lg border border-separator px-6 py-10 text-center">
              <p className="text-base font-medium">No LLM runs yet</p>
              <p className="mx-auto mt-1 max-w-md text-muted">
                Usage appears here after your first run. Runs only start when
                you click Generate on a PR; nothing runs automatically.
              </p>
            </div>
          ) : (
            <>
              <section aria-label="Totals" className="grid grid-cols-3 gap-3">
                {RANGES.map(({ id, label }) => (
                  <TotalsCard
                    key={id}
                    label={label}
                    totals={reports[id].totals}
                    selected={range === id}
                    onSelect={() => setRange(id)}
                  />
                ))}
              </section>

              {report && (
                <>
                  <BarBreakdown
                    title="By day"
                    groups={report.byDay}
                    label={(g) => g.key}
                  />
                  <BarBreakdown
                    title="By PR"
                    groups={report.byPr}
                    label={(g) => g.key}
                  />
                  <BarBreakdown
                    title="By repository"
                    groups={report.byRepository}
                    label={(g) => g.key}
                  />
                  <BarBreakdown
                    title="By purpose"
                    groups={report.byPurpose}
                    label={(g) => PURPOSE_LABELS[g.key] ?? g.key}
                  />
                </>
              )}

              <section aria-labelledby="recent-runs">
                <h2 id="recent-runs" className="text-lg font-semibold">
                  Recent runs
                </h2>
                <ul className="mt-2 divide-y divide-separator rounded-lg border border-separator">
                  {runs.map((run) => (
                    <li
                      key={run.id}
                      className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2 text-sm"
                    >
                      <span className="w-36 shrink-0 text-muted">
                        {new Date(run.createdUnix * 1000).toLocaleString()}
                      </span>
                      <span className="selectable min-w-0 flex-1 truncate">
                        {run.repository}#{run.number}
                        <span className="text-subtle">
                          {" "}
                          · {PURPOSE_LABELS[run.purpose] ?? run.purpose} ·{" "}
                          {MODEL_NAMES[run.model] ?? run.model} ·{" "}
                          {run.revision.slice(0, 7)}
                        </span>
                      </span>
                      <CostBadge
                        data={{
                          inputTokens: run.inputTokens,
                          cacheReadTokens: run.cacheReadTokens,
                          cacheWriteTokens:
                            run.cacheWrite5mTokens + run.cacheWrite1hTokens,
                          outputTokens: run.outputTokens,
                          durationMs: run.durationMs,
                          cost: run.cost,
                          pricingDate: run.pricingDate,
                        }}
                      />
                    </li>
                  ))}
                </ul>
              </section>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

function TotalsCard({
  label,
  totals,
  selected,
  onSelect,
}: {
  label: string;
  totals: UsageTotals;
  selected: boolean;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onSelect}
      aria-pressed={selected}
      title={`Show the breakdowns below for ${label.toLowerCase()}`}
      className={`rounded-lg border px-4 py-3 text-left ${
        selected
          ? "border-accent bg-accent/10"
          : "border-separator hover:bg-fg/[0.04]"
      }`}
    >
      <div className="text-sm text-muted">{label}</div>
      <div className="mt-0.5 text-2xl font-semibold tabular-nums">
        {formatCost(totals.cost)}
      </div>
      <div className="mt-0.5 text-xs text-subtle">
        {totals.runs} {totals.runs === 1 ? "run" : "runs"} · {tokenLine(totals)}
      </div>
    </button>
  );
}

function tokenLine(t: UsageTotals): string {
  return `${formatTokens(totalInputTokens(t))} in (${formatTokens(t.cacheReadTokens)} from cache) · ${formatTokens(t.outputTokens)} out`;
}

/** A simple bar list: one row per group, the bar scaled to the most expensive. */
function BarBreakdown({
  title,
  groups,
  label,
}: {
  title: string;
  groups: UsageGroup[];
  label: (group: UsageGroup) => string;
}) {
  const max = Math.max(...groups.map((g) => g.cost), 0);
  return (
    <section aria-label={title}>
      <h2 className="text-lg font-semibold">{title}</h2>
      {groups.length === 0 ? (
        <p className="mt-1 text-muted">Nothing in this range.</p>
      ) : (
        <ul className="mt-2 space-y-1.5">
          {groups.map((group) => (
            <li
              key={group.key}
              className="grid grid-cols-[minmax(8rem,16rem)_1fr_5rem] items-center gap-3 text-sm"
            >
              <span className="selectable truncate" title={label(group)}>
                {label(group)}
              </span>
              <div className="min-w-0">
                <div
                  className="h-2 rounded-full bg-accent/70"
                  style={{
                    width: `${max > 0 ? Math.max(2, (group.cost / max) * 100) : 2}%`,
                  }}
                />
                <div className="mt-0.5 text-xs text-subtle">
                  {group.runs} {group.runs === 1 ? "run" : "runs"} ·{" "}
                  {tokenLine(group)}
                </div>
              </div>
              <span className="text-right font-medium tabular-nums">
                {formatCost(group.cost)}
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
