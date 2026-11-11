/**
 * A followed PR's review threads in the UI (ticket 14), and the "last opened" marker behind the
 * new-replies badge. Threads live in the core (cached from GitHub, placed on the pinned
 * revision); the UI only keeps what it last loaded.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { core, errorMessage, type FollowedPr, type PullRequestThreads } from "../../lib/core";

const CHANGED = "reviewer:threads-changed";

/** The core refreshed threads outside a sync (after "Send now", ticket 18): reload them. */
export function notifyThreadsChanged() {
  window.dispatchEvent(new Event(CHANGED));
}

export interface PrThreads {
  /** Null until loaded. */
  threads: PullRequestThreads | null;
  error: string | null;
  /** Bumped every time a load settles (0 until the first one did). */
  generation: number;
}

/**
 * The PR's threads, placed on its pinned revision. Reloads when the review moves to another
 * revision and after every sync of the PR (a sync that found it changed refreshed its threads).
 */
export function usePrThreads(pr: FollowedPr): PrThreads {
  const [state, setState] = useState<PrThreads>({ threads: null, error: null, generation: 0 });
  const { repositoryId, number, lastSyncedAt, updatedAt } = pr;
  const pinned = pr.pinnedRevision.number;
  const [reloads, setReloads] = useState(0);
  const reload = useCallback(() => setReloads((n) => n + 1), []);
  useEffect(() => {
    window.addEventListener(CHANGED, reload);
    return () => window.removeEventListener(CHANGED, reload);
  }, [reload]);
  useEffect(() => {
    let cancelled = false;
    core.pullRequestThreads(repositoryId, number).then(
      (threads) =>
        !cancelled && setState((s) => ({ threads, error: null, generation: s.generation + 1 })),
      (error) =>
        !cancelled &&
        setState((s) => ({
          threads: s.threads,
          error: errorMessage(error),
          generation: s.generation + 1,
        })),
    );
    return () => {
      cancelled = true;
    };
  }, [repositoryId, number, pinned, lastSyncedAt, updatedAt, reloads]);
  return state;
}

/**
 * Marks the PR opened while it's shown, each time its threads (re)load: after they loaded, so
 * the replies that are new this time are still marked new in them. `onSeen` runs when that
 * cleared a "new replies" badge, so the followed PRs reload.
 */
export function useMarkOpened(
  pr: FollowedPr,
  shown: boolean,
  generation: number,
  onSeen?: () => void,
) {
  const { repositoryId, number } = pr;
  const latest = useRef({ newReplies: pr.newReplies, onSeen });
  latest.current = { newReplies: pr.newReplies, onSeen };
  useEffect(() => {
    if (!shown || generation === 0) return;
    let cancelled = false;
    core.markPullRequestOpened(repositoryId, number).then(
      () => {
        const { newReplies, onSeen } = latest.current;
        if (!cancelled && newReplies > 0) onSeen?.();
      },
      // Not followed any more (unfollowed meanwhile): nothing to mark.
      () => {},
    );
    return () => {
      cancelled = true;
    };
  }, [shown, generation, repositoryId, number]);
}
