/**
 * The outbox in the UI (ticket 18, story 209): queued replies, resolve actions, top-level comments
 * and reactions.
 * Items live in the core (SQLite); the UI only caches what it last loaded. Every change goes
 * through `core`, then announces itself with a window event so every list on screen reloads (a
 * thread's pending replies, the Discussions tab's queued comments, the outbox list, the PR
 * header's "Review (N)"). "Send now" also tells the PR's threads or conversation to reload, since
 * the core fetched them again right after posting.
 */
import { useCallback, useEffect, useMemo, useState } from "react";
import {
  core,
  errorMessage,
  type NewOutboxItem,
  type OutboxEdit,
  type OutboxItem,
  type PullRequestOutbox,
  type RepositoryId,
  type SentNow,
} from "../../lib/core";
import { refreshAccessStatus } from "../../lib/githubAccess";
import { notifyConversationChanged } from "../conversation/ConversationPanel";
import { notifyReactionsChanged } from "../conversation/Reactions";
import { notifyThreadsChanged } from "../threads/store";

const CHANGED = "reviewer:outbox-changed";

/** Tells every outbox list on screen to reload. */
export function notifyOutboxChanged() {
  window.dispatchEvent(new Event(CHANGED));
}

function useOutboxChanged(reload: () => void) {
  useEffect(() => {
    window.addEventListener(CHANGED, reload);
    return () => window.removeEventListener(CHANGED, reload);
  }, [reload]);
}

/** After a send, whatever shows what was posted reloads too. */
function sent(kind: NewOutboxItem["kind"] | OutboxItem["kind"], result: SentNow): SentNow {
  notifyOutboxChanged();
  if (kind === "comment") notifyConversationChanged();
  else if (kind === "reaction") reactionsChanged();
  else notifyThreadsChanged();
  return result;
}

/** A queued reaction went out or was dropped: the comments it's on show it differently now (in
 * the threads and in the conversation). */
function reactionsChanged() {
  notifyThreadsChanged();
  notifyReactionsChanged();
}

/** Changing the outbox: each call reaches the core, then every list reloads. */
export const outboxActions = {
  async queue(repositoryId: RepositoryId, number: number, item: NewOutboxItem): Promise<OutboxItem> {
    const queued = await core.queueOutboxItem(repositoryId, number, item);
    notifyOutboxChanged();
    return queued;
  },
  async update(id: number, edit: OutboxEdit): Promise<OutboxItem> {
    const updated = await core.updateOutboxItem(id, edit);
    notifyOutboxChanged();
    return updated;
  },
  async remove(item: Pick<OutboxItem, "id" | "kind">): Promise<void> {
    await core.deleteOutboxItem(item.id);
    notifyOutboxChanged();
    if (item.kind === "reaction") reactionsChanged();
  },
  /** Posts what's in a box right away (not queued). Rejects offline; nothing is sent then. */
  async sendNow(repositoryId: RepositoryId, number: number, item: NewOutboxItem): Promise<SentNow> {
    try {
      return sent(item.kind, await core.sendNow(repositoryId, number, item));
    } catch (error) {
      refreshAccessStatus(); // a refused write turns read-only mode on
      throw error;
    }
  },
  /** Sends a queued item right away. */
  async sendItemNow(item: OutboxItem): Promise<SentNow> {
    try {
      return sent(item.kind, await core.sendOutboxItemNow(item.id));
    } catch (error) {
      refreshAccessStatus();
      throw error;
    }
  },
};

export interface PrOutbox {
  /** Null until loaded. */
  items: OutboxItem[] | null;
  error: string | null;
}

/** A followed PR's queued items, kept current. */
export function usePrOutbox(repositoryId: RepositoryId, number: number): PrOutbox {
  const [state, setState] = useState<PrOutbox>({ items: null, error: null });
  const [generation, setGeneration] = useState(0);
  const reload = useCallback(() => setGeneration((n) => n + 1), []);
  useOutboxChanged(reload);
  useEffect(() => {
    let cancelled = false;
    core.pullRequestOutbox(repositoryId, number).then(
      (items) => !cancelled && setState({ items, error: null }),
      (error) => !cancelled && setState((s) => ({ items: s.items, error: errorMessage(error) })),
    );
    return () => {
      cancelled = true;
    };
  }, [repositoryId, number, generation]);
  return state;
}

/**
 * Every followed PR's queued items, kept current. `reloadKey` reloads them when something else
 * may have changed them (unfollowing a PR deletes its items; a publish sends them).
 */
export function useAllOutbox(reloadKey?: unknown): {
  groups: PullRequestOutbox[] | null;
  count: number;
  error: string | null;
} {
  const [groups, setGroups] = useState<PullRequestOutbox[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [generation, setGeneration] = useState(0);
  const reload = useCallback(() => setGeneration((n) => n + 1), []);
  useOutboxChanged(reload);
  useEffect(() => {
    let cancelled = false;
    core.listOutbox().then(
      (list) => {
        if (cancelled) return;
        setGroups(list);
        setError(null);
      },
      (failure) => !cancelled && setError(errorMessage(failure)),
    );
    return () => {
      cancelled = true;
    };
  }, [generation, reloadKey]);
  const count = useMemo(
    () => (groups ?? []).reduce((sum, group) => sum + group.items.length, 0),
    [groups],
  );
  return { groups, count, error };
}
