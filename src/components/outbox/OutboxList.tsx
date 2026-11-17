/**
 * The outbox list (ticket 18), at the top of the drafts panel: every queued reply, resolve
 * action and top-level comment on every followed PR, grouped by PR, each with the thread it's
 * about. Items are edited, deleted or sent right away here; publishing a PR's review sends the
 * rest.
 */
import { PaperAirplaneIcon } from "@primer/octicons-react";
import type { FollowedPr, PullRequestOutbox, RepositoryId } from "../../lib/core";
import { useReadOnly } from "../../lib/githubAccess";
import { useOffline } from "../publish/online";
import { OutboxItemCard } from "./OutboxItemCard";
import { useAllOutbox } from "./store";
import { CurrentPr } from "../pr/currentPr";

interface PrKey {
  repositoryId: RepositoryId;
  number: number;
}

export function OutboxSection({
  followed,
  onOpenPr,
}: {
  /** Reloads the list when PRs are unfollowed (their items go with them). */
  followed: FollowedPr[] | null;
  onOpenPr: (pr: PrKey) => void;
}) {
  const { groups, count, error } = useAllOutbox(followed);
  // Both hooks run on every render (`||` would skip the second while offline, and React needs
  // the same hooks in the same order each time).
  const disconnected = useOffline();
  const readOnly = useReadOnly();
  const offline = disconnected || readOnly;
  if (!error && (groups === null || groups.length === 0)) return null;

  return (
    <section aria-label="Outbox" className="border-b border-separator">
      <header className="flex items-center gap-2 border-b border-separator bg-surface/60 px-4 py-2">
        <PaperAirplaneIcon size={14} className="text-muted" />
        <h3 className="text-sm font-semibold">Outbox</h3>
        <span className="text-sm tabular-nums text-muted">{count}</span>
        <span className="ml-auto text-xs text-subtle">Sent with your next review</span>
      </header>
      {error && <p className="selectable px-4 py-3 text-sm text-danger">{error}</p>}
      {(groups ?? []).map((group) => (
        <Group
          key={`${group.repositoryId}#${group.number}`}
          group={group}
          offline={offline}
          onOpen={() => onOpenPr({ repositoryId: group.repositoryId, number: group.number })}
        />
      ))}
    </section>
  );
}

function Group({
  group,
  offline,
  onOpen,
}: {
  group: PullRequestOutbox;
  offline: boolean;
  onOpen: () => void;
}) {
  const count = group.items.length;
  return (
    <div className="px-3 py-3">
      <div className="flex items-baseline gap-2">
        <button
          type="button"
          onClick={onOpen}
          className="min-w-0 flex-1 truncate text-left text-sm font-semibold hover:underline"
          title={`Open #${group.number} · ${group.title}`}
        >
          {group.title} <span className="font-normal text-muted">#{group.number}</span>
        </button>
        {group.state !== "open" && (
          <span className="shrink-0 rounded bg-warning/15 px-1.5 py-px text-2xs font-medium text-warning">
            {group.state === "merged" ? "Merged" : "Closed"}
          </span>
        )}
        <span className="shrink-0 text-xs text-subtle" title={group.repository}>
          {count} queued
        </span>
      </div>
      {/* Outside the PR's view: editing an item still says which PR (attachments). */}
      <CurrentPr.Provider value={{ repositoryId: group.repositoryId, number: group.number }}>
        <ul className="mt-2 space-y-2">
          {group.items.map((item) => (
            <li key={item.id}>
              <OutboxItemCard item={item} offline={offline} context />
            </li>
          ))}
        </ul>
      </CurrentPr.Provider>
    </div>
  );
}
