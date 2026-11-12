/**
 * Threads in the diff stream: the `thread` row (a published thread, or the marker for threads on
 * removed lines an applied block hides) and the file header's thread count.
 */
import clsx from "clsx";
import { CommentDiscussionIcon } from "@primer/octicons-react";
import { useRef, type ReactNode } from "react";
import type { Thread } from "../../lib/core";
import type { RowContext } from "../diff/rows";
import { threadLocation } from "./format";
import type { ThreadRow } from "./layout";
import { ThreadCard } from "./ThreadCard";
import type { RowThreads } from "./useThreads";

/** A body row of a file card (as in `rows.tsx`). */
function Card({ children }: { children: ReactNode }) {
  return (
    <div className="px-4">
      <div className="border-x border-separator">{children}</div>
    </div>
  );
}

export function ThreadRowView({ row, context }: { row: ThreadRow; context: RowContext }) {
  const box = useRef<HTMLDivElement>(null);
  const threads = context.threads;
  if (!threads) return null;
  const { item } = row;
  return (
    <Card>
      <div ref={box} className="py-1.5 pl-[3.25rem] pr-3">
        {item.kind === "hidden" ? (
          <HiddenThreads
            threads={item.threads}
            revealed={item.revealed}
            onToggle={() => threads.onToggleHidden(row.file, item.hunk)}
          />
        ) : (
          <ThreadCard
            thread={item.thread}
            collapsed={threads.isCollapsed(item.thread)}
            onToggle={() => {
              // Expanding scrolls the thread up into view; folding leaves the scroll alone.
              const expanding = threads.isCollapsed(item.thread);
              threads.onToggle(item.thread);
              if (expanding && box.current) threads.reveal?.(box.current);
            }}
            onReply={threads.onReply}
          />
        )}
      </div>
    </Card>
  );
}

/** Threads on removed lines of an applied block: the lines are hidden, the threads aren't. */
function HiddenThreads({
  threads,
  revealed,
  onToggle,
}: {
  threads: Thread[];
  revealed: boolean;
  onToggle: () => void;
}) {
  const lines = threads.map((thread) => threadLocation(thread).toLowerCase()).join(", ");
  const open = threads.filter((thread) => !thread.isResolved).length;
  return (
    <button
      type="button"
      aria-expanded={revealed}
      className="flex w-full items-center gap-2 rounded-md border border-fg/20 bg-raised px-2 py-1 text-left text-xs text-muted hover:bg-fg/[0.03]"
      title={`On ${lines}, which this applied hunk hides. Hold ⌥ to show the lines.`}
      onClick={onToggle}
    >
      <CommentDiscussionIcon size={12} className={clsx(open > 0 ? "text-fg" : "text-subtle")} />
      <span>
        {threads.length === 1 ? "1 thread" : `${threads.length} threads`} on removed lines hidden
        here
        {open > 0 && open < threads.length ? ` (${open} unresolved)` : ""}
      </span>
      <span className="ml-auto text-subtle">
        {revealed ? "Hide" : "Show"} · hold ⌥ for the lines
      </span>
    </button>
  );
}

/**
 * The file header's thread count. A collapsed file (by hand, or fully applied) hides its
 * threads, so its header says "N threads" in words.
 */
export function FileThreadsMark({
  file,
  threads,
  collapsed = false,
}: {
  file: number;
  threads: RowThreads;
  collapsed?: boolean;
}) {
  const counts = threads.fileThreads[file];
  if (!counts || counts.total === 0) return null;
  const { total, open } = counts;
  const label = `${total} ${total === 1 ? "thread" : "threads"} on GitHub${
    open < total ? `, ${open} unresolved` : ""
  }`;
  return (
    <span
      title={label}
      aria-label={label}
      className={clsx(
        "inline-flex h-6 shrink-0 select-none items-center gap-1 px-1 text-xs font-medium tabular-nums",
        open > 0 ? "text-fg/80" : "text-subtle",
      )}
    >
      <CommentDiscussionIcon size={13} />
      {collapsed ? `${total} ${total === 1 ? "thread" : "threads"}` : total}
    </span>
  );
}
