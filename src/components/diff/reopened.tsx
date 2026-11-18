/**
 * Reopened blocks (ticket 11): a block that was applied before the review moved to this revision
 * and changed since. It renders with a "changed since you applied it" label and, by default, as
 * a **diff of the diffs**: the lines of what was applied and of what the block says now, marked
 * where they differ, so only the change since applying needs reading. The label toggles back to
 * the normal diff, and applying the block (the label's eye, the hunk's eye, `v`) clears the
 * reopened state.
 *
 * This is a pass over the stream model (`withReopened`) plus two row kinds, so the base model
 * stays as it is: the label row goes right before the block's first line (or after the notice of
 * a file shown as a single item), and in diff-of-diffs mode the block's own lines give way to
 * diff-of-diffs rows. Long unchanged runs of a diff of diffs (a regenerated lockfile) fold into
 * one "unchanged lines" row, unless the file is shown in full (its Full file, `f`): then every line
 * shows. Holding ⌥ (peek) shows reopened blocks as their normal diff, the change as it is now.
 */
import clsx from "clsx";
import type { ReactNode } from "react";
import type { DiffOfDiffsLine, ReopenedBlock } from "../../lib/core";
import { sourceLabel } from "./AppliedSourceBadge";
import { AppliedIcon } from "./icons";
import type { Row, StreamModel } from "./model";
import type { PerBlock } from "./review";

/** Unchanged lines kept around each change of a diff of diffs; longer runs fold. */
const DIFF_OF_DIFFS_CONTEXT = 3;

export type ReopenedRow = Extract<Row, { type: "reopened" }>;
export type DiffOfDiffsRow = Extract<Row, { type: "diffOfDiffs" }>;

/** What reopened rows need from the viewer. */
export interface ReopenedRowContext {
  /** Per file, per block. */
  blocks: PerBlock<ReopenedBlock>;
  /** The PR being reviewed, to name where a block had been applied. */
  number: number;
  /** Whether a reopened block shows as a diff of diffs (the default) or as the normal diff. */
  showsDiffOfDiffs: (file: number, block: number) => boolean;
  onToggleMode: (file: number, block: number) => void;
  /** Applies just this block, which clears its reopened state. */
  onApply: (file: number, block: number) => void;
}

/** A diff of diffs as rows: a line, or (`line` null) `skipped` folded lines, from index `at`. */
interface Entry {
  line: DiffOfDiffsLine | null;
  skipped: number;
  at: number;
}

/** The lines of a diff of diffs, with long unchanged runs folded into `skipped` entries. */
function folded(lines: DiffOfDiffsLine[]): Entry[] {
  const keep = lines.map(() => false);
  lines.forEach((line, index) => {
    if (line.change === "unchanged") return;
    const from = Math.max(0, index - DIFF_OF_DIFFS_CONTEXT);
    const to = Math.min(lines.length - 1, index + DIFF_OF_DIFFS_CONTEXT);
    for (let at = from; at <= to; at++) keep[at] = true;
  });
  if (!keep.includes(true)) return unfoldedEntries(lines);
  const out: Entry[] = [];
  for (let index = 0; index < lines.length;) {
    if (keep[index]) {
      out.push({ line: lines[index], skipped: 0, at: index });
      index++;
      continue;
    }
    let end = index;
    while (end < lines.length && !keep[end]) end++;
    // Folding one or two lines saves nothing.
    if (end - index <= 2) {
      for (let at = index; at < end; at++) out.push({ line: lines[at], skipped: 0, at });
    } else {
      out.push({ line: null, skipped: end - index, at: index });
    }
    index = end;
  }
  return out;
}

function unfoldedEntries(lines: DiffOfDiffsLine[]): Entry[] {
  return lines.map((line, at) => ({ line, skipped: 0, at }));
}

/**
 * Per line of a diff of diffs, the index of the block line it is in the normal diff: lines still
 * there (unchanged, added since) count in order; a line gone since applying takes the next one's.
 */
function currentIndexes(lines: DiffOfDiffsLine[]): number[] {
  let current = 0;
  return lines.map((line) => (line.change === "removed" ? current : current++));
}

/** The line row keys a diff-of-diffs row covering lines `at..at+count` stands for. */
function aliasesOf(keys: string[], indexes: number[], at: number, count: number): string[] {
  if (keys.length === 0) return [];
  const out = new Set<string>();
  for (let index = at; index < at + count; index++) {
    out.add(keys[Math.min(indexes[index], keys.length - 1)]);
  }
  return [...out];
}

/** Whether a diff of diffs folds lines away (so showing the file in full shows more). */
export function foldsLines(lines: DiffOfDiffsLine[]): boolean {
  return folded(lines).some(({ skipped }) => skipped > 0);
}

/**
 * `model` with reopened blocks decorated: a label row before each one and, for blocks shown as a
 * diff of diffs, their lines replaced by diff-of-diffs rows, folded unless `unfolded` says the
 * file is shown in full. Row indexes (`fileRows`, `stops`) follow. Returns `model` itself when
 * nothing reopened.
 */
export function withReopened(
  model: StreamModel,
  reopened: PerBlock<ReopenedBlock> | null,
  showsDiffOfDiffs: (file: number, block: number) => boolean,
  unfolded: (file: number) => boolean,
): StreamModel {
  if (!reopened?.some((file) => file.some(Boolean))) return model;
  const rows: Row[] = [];
  const moved: number[] = new Array<number>(model.rows.length);
  const labelled = new Set<string>();
  // The keys of each reopened block's line rows in the normal diff, in order.
  const lineKeys = new Map<string, string[]>();
  for (const row of model.rows) {
    if (row.type !== "line" || row.line.block === null) continue;
    if (!reopened[row.file]?.[row.line.block]) continue;
    const id = `${row.file}:${row.line.block}`;
    const keys = lineKeys.get(id) ?? [];
    keys.push(row.key);
    lineKeys.set(id, keys);
  }

  const decorate = (file: number, hunk: number | null, block: number, item: ReopenedBlock) => {
    labelled.add(`${file}:${block}`);
    rows.push({ type: "reopened", key: `${file}r${block}`, file, hunk, block });
    if (!showsDiffOfDiffs(file, block)) return;
    const entries = unfolded(file)
      ? unfoldedEntries(item.diffOfDiffs)
      : folded(item.diffOfDiffs);
    const keys = lineKeys.get(`${file}:${block}`) ?? [];
    const indexes = currentIndexes(item.diffOfDiffs);
    entries.forEach(({ line, skipped, at }, index) =>
      rows.push({
        type: "diffOfDiffs",
        key: `${file}r${block}d${index}`,
        file,
        hunk,
        block,
        line,
        skipped,
        aliases: aliasesOf(keys, indexes, at, line ? 1 : skipped),
      }),
    );
  };

  model.rows.forEach((row, index) => {
    if (row.type === "line" && row.line.block !== null) {
      const block = row.line.block;
      const item = reopened[row.file]?.[block];
      if (item) {
        if (!labelled.has(`${row.file}:${block}`)) decorate(row.file, row.hunk, block, item);
        if (showsDiffOfDiffs(row.file, block)) {
          // The diff of diffs stands in for the block's lines.
          moved[index] = rows.length - 1;
          return;
        }
      }
    }
    moved[index] = rows.length;
    rows.push(row);
    if (row.type === "notice") {
      // A file shown as a single item: its blocks have no lines to stand next to.
      reopened[row.file]?.forEach((item, block) => {
        if (item && !labelled.has(`${row.file}:${block}`)) decorate(row.file, null, block, item);
      });
    }
  });

  return {
    rows,
    fileRows: model.fileRows.map((row) => moved[row]),
    stops: model.stops.map((stop) => ({ ...stop, row: moved[stop.row] })),
  };
}

/** A body row of a file card (as in `rows.tsx`). */
function Card({ children, className }: { children?: ReactNode; className?: string }) {
  return (
    <div className="px-4">
      <div className={clsx("border-x border-separator", className)}>{children}</div>
    </div>
  );
}

/** "Changed since you applied it", where it had been applied, and the mode toggle. */
export function ReopenedLabelRow({
  row,
  context,
}: {
  row: ReopenedRow;
  context: ReopenedRowContext | undefined;
}) {
  const item = context?.blocks[row.file]?.[row.block];
  if (!context || !item) return <Card className="h-7" />;
  const diffOfDiffs = context.showsDiffOfDiffs(row.file, row.block);
  const where = sourceLabel(item.source, context.number);
  const title = item.source.title ? ` (#${item.source.number} “${item.source.title}”)` : "";
  return (
    <Card>
      <div className="flex h-7 items-center gap-2 bg-warning/[0.08] pl-3 pr-2 text-xs">
        <span
          className="min-w-0 truncate font-medium text-warning"
          title={`You applied an earlier version of this change (${where}${title}). It changed since; the diff of diffs shows how.`}
        >
          Changed since you applied it
          <span className="font-normal text-muted"> · {where}</span>
        </span>
        <span
          className="ml-auto flex shrink-0 items-center rounded-md bg-fg/[0.06] p-px"
          role="group"
          aria-label="Show this change as"
        >
          <ModeButton
            pressed={diffOfDiffs}
            onClick={() => context.onToggleMode(row.file, row.block)}
          >
            Diff of diffs
          </ModeButton>
          <ModeButton
            pressed={!diffOfDiffs}
            onClick={() => context.onToggleMode(row.file, row.block)}
          >
            Diff
          </ModeButton>
        </span>
        {/* The eye every hunk has: viewing (applying) the change as it is now. */}
        <button
          type="button"
          aria-label="Mark as viewed"
          title="Mark as viewed: it then reads as resulting code"
          className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded text-muted transition-colors hover:bg-accent/15 hover:text-accent"
          onClick={() => context.onApply(row.file, row.block)}
        >
          <AppliedIcon state="unapplied" />
        </button>
      </div>
    </Card>
  );
}

function ModeButton({
  pressed,
  onClick,
  children,
}: {
  pressed: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      aria-pressed={pressed}
      className={clsx(
        "h-5 rounded px-1.5 text-2xs font-medium transition-colors",
        pressed ? "bg-raised text-fg shadow-sm" : "text-muted hover:text-fg",
      )}
      onClick={pressed ? undefined : onClick}
    >
      {children}
    </button>
  );
}

const CHANGE = {
  unchanged: { row: "", mark: "", label: undefined },
  removed: {
    row: "bg-danger/[0.07]",
    mark: "−",
    label: "Only in the version you applied",
  },
  added: {
    row: "bg-success/[0.08]",
    mark: "+",
    label: "New since you applied it",
  },
} as const;

/**
 * The row's tint: what changed since applying, in the colours of the code as it ends up. A line
 * gone since then is red (struck through); a new one is green when the change adds it and red
 * when it now removes it, as in the diff, so the green rows always read as the resulting code.
 */
function tintOf(change: DiffOfDiffsLine["change"], sign: string): { row: string; label?: string } {
  if (change === "added" && sign === "-") {
    return {
      row: CHANGE.removed.row,
      label: "New since you applied it: the change now removes this line",
    };
  }
  return CHANGE[change];
}

/**
 * One line of a diff of diffs: the outer mark says how it changed since applying, the inner sign
 * is the line's own (`-` removed / `+` added by the change); the tint is `tintOf`'s.
 */
export function DiffOfDiffsLineRow({ row }: { row: DiffOfDiffsRow }) {
  if (!row.line) {
    return (
      <Card>
        <div className="flex min-h-5 items-center bg-fg/[0.02] pl-[5.5rem] font-mono text-[11px] leading-5 text-subtle">
          ⋯ {row.skipped} unchanged {row.skipped === 1 ? "line" : "lines"}
        </div>
      </Card>
    );
  }
  const { change, text } = row.line;
  const tone = CHANGE[change];
  const sign = text.charAt(0);
  const tint = tintOf(change, sign);
  const inner = sign === "-" ? "text-danger/80" : sign === "+" ? "text-success/80" : "text-subtle";
  return (
    <Card>
      <div
        className={clsx("flex min-h-5 font-mono text-[12px] leading-5", tint.row)}
        title={tint.label}
      >
        <span
          className={clsx(
            "w-[5.5rem] shrink-0 select-none pr-3 text-right",
            change === "removed" ? "text-danger" : change === "added" ? "text-success" : "",
          )}
        >
          {tone.mark}
        </span>
        <span className={clsx("w-5 shrink-0 select-none text-center", inner)}>
          {sign === "\\" ? "" : sign === "-" ? "−" : sign}
        </span>
        <code
          className={clsx(
            "selectable min-w-0 flex-1 whitespace-pre-wrap pr-3 [overflow-wrap:anywhere]",
            change === "removed" && "text-muted line-through decoration-danger/40",
            sign === "\\" && "italic text-subtle",
          )}
        >
          {sign === "\\" ? text : text.slice(1)}
        </code>
      </div>
    </Card>
  );
}
