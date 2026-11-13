/**
 * Replies and resolves on review threads (ticket 18). A followed PR's view provides a
 * `ThreadOutbox` through context, so every thread card (inline in the diff, or in the Outdated
 * section) can show what's queued on it, open its reply box and resolve it, without threading
 * props through the diff viewer:
 *
 * - **Reply**: the card's Reply button, or `r` on the thread under the pointer (or the one with
 *   keyboard focus), opens the reply box (`ReplyBox`). A queued reply shows in the card as a
 *   dashed "Queued reply" until it's sent.
 * - **Resolve / Unresolve**: a button in the card's footer queues the action for your next
 *   publish; `⌘`-click applies it on GitHub at once (Send now; while offline, `⌘`-click queues
 *   it too). A queued action shows as "Resolve queued" with Undo, and as a chip in the card's
 *   header, so it's visible on a folded thread.
 */
import { createContext, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  type FollowedPr,
  type OutboxItem,
  type PullRequestThreads,
  type Thread,
  type ThreadAction,
} from "../../lib/core";
import { outboxActions } from "../outbox/store";
import { useReadOnly } from "../../lib/githubAccess";
import { useOffline } from "../publish/online";

export interface ThreadOutbox {
  /** GitHub looks unreachable: Send now is disabled. */
  offline: boolean;
  /** What's queued on a thread, oldest first. */
  itemsFor: (threadId: string) => OutboxItem[];
  isReplying: (threadId: string) => boolean;
  openReply: (threadId: string) => void;
  closeReply: (threadId: string) => void;
  queueReply: (thread: Thread, body: string, action: ThreadAction | null) => Promise<void>;
  /** Posts a reply right away; resolves with a note when only part went out. */
  sendReply: (thread: Thread, body: string, action: ThreadAction | null) => Promise<void>;
  /** Queues a resolve or unresolve, or applies it on GitHub now. */
  resolve: (thread: Thread, action: ThreadAction, now: boolean) => Promise<void>;
  /** A note about the last send on a thread (the reply went out, its resolve didn't). */
  noticeFor: (threadId: string) => string | null;
  dismissNotice: (threadId: string) => void;
}

export const ThreadOutboxContext = createContext<ThreadOutbox | null>(null);

/** The PR view's `ThreadOutbox`, and `r` while the view is active. */
export function useThreadOutbox({
  pr,
  threads,
  items,
  active,
}: {
  pr: FollowedPr;
  threads: PullRequestThreads | null;
  /** The PR's queued items; null while loading. */
  items: OutboxItem[] | null;
  active: boolean;
}): ThreadOutbox {
  const { repositoryId, number } = pr;
  // Read-only credentials can't send now either: like offline, everything queues.
  // Both hooks run on every render (`||` would skip the second while offline, and React needs
  // the same hooks in the same order each time).
  const disconnected = useOffline();
  const readOnly = useReadOnly();
  const offline = disconnected || readOnly;
  const [replying, setReplying] = useState<ReadonlySet<string>>(() => new Set());
  const [notices, setNotices] = useState<ReadonlyMap<string, string>>(() => new Map());

  const byThread = useMemo(() => {
    const map = new Map<string, OutboxItem[]>();
    for (const item of items ?? []) {
      if (!item.threadId) continue;
      const list = map.get(item.threadId);
      if (list) list.push(item);
      else map.set(item.threadId, [item]);
    }
    return map;
  }, [items]);

  const openReply = useCallback((threadId: string) => {
    setReplying((current) => (current.has(threadId) ? current : new Set([...current, threadId])));
  }, []);
  const closeReply = useCallback((threadId: string) => {
    setReplying((current) => {
      if (!current.has(threadId)) return current;
      const next = new Set(current);
      next.delete(threadId);
      return next;
    });
  }, []);
  const notify = useCallback((threadId: string, text: string | null) => {
    setNotices((current) => {
      const next = new Map(current);
      if (text) next.set(threadId, text);
      else next.delete(threadId);
      return next;
    });
  }, []);

  const queueReply = useCallback(
    async (thread: Thread, body: string, action: ThreadAction | null) => {
      await outboxActions.queue(repositoryId, number, {
        kind: "reply",
        threadId: thread.id,
        body,
        action,
      });
      notify(thread.id, null);
    },
    [repositoryId, number, notify],
  );
  const sendReply = useCallback(
    async (thread: Thread, body: string, action: ThreadAction | null) => {
      const sent = await outboxActions.sendNow(repositoryId, number, {
        kind: "reply",
        threadId: thread.id,
        body,
        action,
      });
      notify(thread.id, sent.partial);
    },
    [repositoryId, number, notify],
  );
  const resolve = useCallback(
    async (thread: Thread, action: ThreadAction, now: boolean) => {
      const item = { kind: "resolveAction" as const, threadId: thread.id, action };
      if (now) await outboxActions.sendNow(repositoryId, number, item);
      else await outboxActions.queue(repositoryId, number, item);
      notify(thread.id, null);
    },
    [repositoryId, number, notify],
  );

  // `r`: reply to the thread under the pointer, or the one holding keyboard focus.
  const hovered = useRef<string | null>(null);
  const latest = useRef(threads);
  latest.current = threads;
  useEffect(() => {
    if (!active) return;
    const onOver = (event: MouseEvent) => {
      hovered.current = threadIdAt(event.target);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.key !== "r") return;
      if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
      if (isEditable(event.target)) return;
      const id = threadIdAt(document.activeElement) ?? hovered.current;
      const all = latest.current ? [...latest.current.placed, ...latest.current.outdated] : [];
      const thread = id ? all.find((candidate) => candidate.id === id) : undefined;
      if (!thread || !thread.viewerCanReply) return;
      event.preventDefault();
      openReply(thread.id);
    };
    window.addEventListener("mouseover", onOver);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("mouseover", onOver);
      window.removeEventListener("keydown", onKeyDown);
      hovered.current = null;
    };
  }, [active, openReply]);

  return useMemo<ThreadOutbox>(
    () => ({
      offline,
      itemsFor: (threadId) => byThread.get(threadId) ?? NONE,
      isReplying: (threadId) => replying.has(threadId),
      openReply,
      closeReply,
      queueReply,
      sendReply,
      resolve,
      noticeFor: (threadId) => notices.get(threadId) ?? null,
      dismissNotice: (threadId) => notify(threadId, null),
    }),
    [offline, byThread, replying, openReply, closeReply, queueReply, sendReply, resolve, notices, notify],
  );
}

const NONE: OutboxItem[] = [];

/** The visible thread card holding `target`, if any. */
function threadIdAt(target: EventTarget | null): string | null {
  if (!(target instanceof Element)) return null;
  const card = target.closest("[data-thread-id]");
  // Cards in a hidden tab don't count.
  if (!card || card.closest('[aria-hidden="true"]')) return null;
  return card.getAttribute("data-thread-id");
}

function isEditable(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
  );
}
