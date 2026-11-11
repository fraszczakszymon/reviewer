/**
 * The Outdated section at the top of the Changes tab (ticket 14): review threads that can't be
 * placed on the pinned revision (their lines or file are gone, or the file left the diff). It
 * folds to one bar; opened, it lists each thread by its original path and lines, and each entry
 * opens to its comments. Kept above the diff rather than in Discussions so every review thread
 * stays one place: the Changes tab.
 */
import { ChevronRightIcon, HistoryIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { useState } from "react";
import type { Thread } from "../../lib/core";
import { shortOid } from "../prs/format";
import { originLocation, outdatedLabel } from "./format";
import { ThreadCard } from "./ThreadCard";

export function OutdatedThreads({
  threads,
  head,
  onReply,
}: {
  threads: Thread[];
  /** The pinned revision's head commit. */
  head: string;
  onReply?: (thread: Thread) => void;
}) {
  const [open, setOpen] = useState(false);
  /** Threads opened to their comments. */
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(() => new Set());
  if (threads.length === 0) return null;
  const unresolved = threads.filter((thread) => !thread.isResolved).length;

  return (
    <section
      aria-label="Outdated threads"
      className="shrink-0 border-b border-separator bg-surface/60"
    >
      <button
        type="button"
        aria-expanded={open}
        className="flex h-8 w-full items-center gap-2 px-4 text-left text-xs text-muted hover:bg-fg/[0.03]"
        onClick={() => setOpen(!open)}
      >
        <ChevronRightIcon
          size={12}
          className={clsx("shrink-0 text-subtle transition-transform", open && "rotate-90")}
        />
        <HistoryIcon size={12} className="shrink-0" />
        <span className="font-medium text-fg">Outdated</span>
        <span>
          {threads.length} {threads.length === 1 ? "thread" : "threads"} can't be placed on{" "}
          <span className="font-mono">{shortOid(head)}</span>
          {unresolved > 0 && ` · ${unresolved} unresolved`}
        </span>
      </button>
      {open && (
        <div className="max-h-[45vh] space-y-1.5 overflow-y-auto px-4 pb-3 pt-1">
          {threads.map((thread) => {
            const reason =
              thread.position.kind === "outdated" ? outdatedLabel(thread.position.reason) : null;
            const isExpanded = expanded.has(thread.id);
            return (
              <ThreadCard
                key={thread.id}
                thread={thread}
                collapsed={!isExpanded}
                onToggle={() =>
                  setExpanded((current) => {
                    const next = new Set(current);
                    if (next.has(thread.id)) next.delete(thread.id);
                    else next.add(thread.id);
                    return next;
                  })
                }
                location={
                  <span className="font-mono" title={originTitle(thread)}>
                    {originLocation(thread)}
                  </span>
                }
                extra={
                  reason && (
                    <span
                      className="rounded bg-fg/[0.06] px-1.5 py-px text-2xs font-medium text-muted"
                      title={reason.title}
                    >
                      {reason.label}
                    </span>
                  )
                }
                onReply={onReply}
              />
            );
          })}
        </div>
      )}
    </section>
  );
}

function originTitle(thread: Thread): string {
  const commit = thread.origin.commit;
  return commit ? `Written on ${shortOid(commit)}` : "Where the thread was written";
}
