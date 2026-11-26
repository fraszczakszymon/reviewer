/**
 * A reopened block's label (story 211): right above the block, in both modes, so you always see
 * which change reopened and what ⌥ does to it. Without ⌥ the block reads as what changed since
 * you viewed it (`since.ts`); with ⌥ held, as the PR's diff against the base. The label says
 * which one is showing, where you viewed the block, and has the block's own eye.
 */
import clsx from "clsx";
import type { ReactNode } from "react";
import type { AppliedSource, ReopenedBlock } from "../../lib/core";
import { shortOid } from "../prs/format";
import { Kbd } from "../ui";
import { AppliedIcon } from "./icons";
import type { Row } from "./model";
import type { PerBlock } from "./review";

/** Reopened blocks, as rows show them. */
export interface RowReopened {
  /** Per item, per block. */
  blocks: PerBlock<ReopenedBlock>;
  /** The PR being reviewed, to name where a block was viewed. */
  number: number;
  /** ⌥ is held: reopened blocks show the diff against the base. */
  peek: boolean;
  /** Views just this block, which clears its reopened state. */
  onApply: (file: number, block: number) => void;
}

/** "viewed in a1b2c3d", or "viewed in #4 · a1b2c3d" for another PR. */
function viewedIn(source: AppliedSource, number: number): string {
  const revision = shortOid(source.headOid);
  return source.number === number ? `viewed in ${revision}` : `viewed in #${source.number} · ${revision}`;
}

/** A body row of a file card (as in `rows.tsx`). */
function Card({ children, className }: { children?: ReactNode; className?: string }) {
  return (
    <div className="px-4">
      <div className={clsx("border-x border-separator", className)}>{children}</div>
    </div>
  );
}

export function ReopenedLabelRow({
  row,
  context,
}: {
  row: Extract<Row, { type: "reopened" }>;
  context: RowReopened | undefined;
}) {
  const item = context?.blocks[row.file]?.[row.block];
  if (!context || !item) return <Card className="h-7" />;
  const where = viewedIn(item.source, context.number);
  const title = item.source.title ? ` (#${item.source.number} “${item.source.title}”)` : "";
  return (
    <Card>
      <div className="flex h-7 items-center gap-2 border-y border-warning/25 bg-warning/[0.10] pl-3 pr-2 text-xs shadow-[inset_3px_0_0_rgb(var(--warning)/0.75)]">
        <span
          className="min-w-0 truncate font-medium text-warning"
          title={
            context.peek
              ? "The PR's diff against the base, as GitHub shows it. Release ⌥ for what changed since you viewed it."
              : `You viewed an earlier version of this change (${where}${title}). Red is how you viewed it, green how it is now. Hold ⌥ for the diff against the base.`
          }
        >
          {context.peek ? "Reopened · diff against the base" : "Reopened · changed since you viewed it"}
          <span className="font-normal text-muted"> · {where}</span>
        </span>
        <span className="ml-auto flex shrink-0 items-center gap-1 text-2xs text-muted">
          {context.peek ? (
            <>
              release <Kbd>⌥</Kbd> for the changes since you viewed it
            </>
          ) : (
            <>
              hold <Kbd>⌥</Kbd> for the diff against the base
            </>
          )}
        </span>
        {/* The eye every hunk has: viewing the change as it is now. */}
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
