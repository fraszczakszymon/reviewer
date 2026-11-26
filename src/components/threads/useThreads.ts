/**
 * Existing review threads in the diff viewer (ticket 14). `LoadedDiff` calls `useThreads` with
 * the stream model it built (reopened blocks swapped in, before drafts); the hook returns that model
 * with the thread rows inserted (see `layout.ts`) and what rows need to draw them
 * (`RowThreads`). What the reviewer opens or folds is kept here, outside the virtualized rows.
 */
import { useCallback, useMemo, useState } from "react";
import type { DiffFile, DiffView, PullRequestThreads, Thread } from "../../lib/core";
import type { FileState, StreamModel } from "../diff/model";
import { countThreads, withThreads } from "./layout";

/** What the host passes the diff viewer about the PR's threads. */
export interface ThreadsSource {
  /** The PR's threads placed on its pinned revision; null until loaded. */
  data: PullRequestThreads | null;
  /** Replying (ticket 18): when set, thread cards show a Reply button. */
  onReply?: (thread: Thread) => void;
  /** A thread to scroll to ("Show in Changes" from Discussions); `onRevealed` once done. */
  reveal?: { threadId: string } | null;
  onRevealed?: () => void;
}

/** What rows need to draw threads. */
export interface RowThreads {
  /** Whether a thread shows folded to one line (resolved ones start folded). */
  isCollapsed: (thread: Thread) => boolean;
  onToggle: (thread: Thread) => void;
  /** Opens or closes the threads an applied hunk hides on its removed lines. */
  onToggleHidden: (file: number, hunk: number) => void;
  /** Per file of the view: threads placed in it, and how many are unresolved. */
  fileThreads: { total: number; open: number }[];
  onReply?: (thread: Thread) => void;
  /** Brings an expanded thread's card into view (the stream scrolls to it). */
  reveal?: (element: HTMLElement) => void;
}

export function useThreads({
  source,
  view,
  files,
  states,
  baseModel,
  reveal,
}: {
  source: ThreadsSource | undefined;
  view: DiffView;
  /** Files as shown (a noise file's loaded diff replaces its summary). */
  files: DiffFile[];
  states: Record<number, FileState>;
  baseModel: StreamModel;
  /** Scrolls an expanded thread into view. */
  reveal?: (element: HTMLElement) => void;
}): { model: StreamModel; threads: RowThreads | null; outdated: Thread[] } {
  // Threads placed on another revision than the one shown (mid-reload after a move) wait.
  const data = source?.data?.headOid === view.commits.head ? source.data : null;
  const placed = data?.placed ?? null;
  /** Threads whose folded state the reviewer flipped. */
  const [flipped, setFlipped] = useState<ReadonlySet<string>>(() => new Set());
  /** Applied hunks whose hidden threads are shown: `file:hunk`. */
  const [revealed, setRevealed] = useState<ReadonlySet<string>>(() => new Set());

  const model = useMemo(
    () =>
      placed
        ? withThreads(baseModel, files, {
            threads: placed,
            collapsed: (file) => !!states[file]?.collapsed,
            revealed: (file, hunk) => revealed.has(`${file}:${hunk}`),
          })
        : baseModel,
    [placed, baseModel, files, states, revealed],
  );

  const isCollapsed = useCallback(
    (thread: Thread) => thread.isResolved !== flipped.has(thread.id),
    [flipped],
  );
  const onToggle = useCallback((thread: Thread) => {
    setFlipped((current) => {
      const next = new Set(current);
      if (next.has(thread.id)) next.delete(thread.id);
      else next.add(thread.id);
      return next;
    });
  }, []);
  const onToggleHidden = useCallback((file: number, hunk: number) => {
    setRevealed((current) => {
      const key = `${file}:${hunk}`;
      const next = new Set(current);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  }, []);
  const fileThreads = useMemo(() => countThreads(files, placed ?? []), [files, placed]);
  const onReply = source?.onReply;

  const threads = useMemo<RowThreads | null>(
    () =>
      placed
        ? { isCollapsed, onToggle, onToggleHidden, fileThreads, onReply, reveal }
        : null,
    [placed, isCollapsed, onToggle, onToggleHidden, fileThreads, onReply, reveal],
  );
  return { model, threads, outdated: data?.outdated ?? NONE };
}

const NONE: Thread[] = [];
