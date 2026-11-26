/**
 * The home screen: every open PR of every added repository, one section per repository (the same
 * rows, stacks and actions as a repository's list), with a filter on titles, the lists' filter
 * toggles (Show drafts, Assigned to me, Unassigned, Mine) and Refresh (spinning while any list
 * refreshes, story 208). It opens from the sidebar's Home button
 * and is where the app starts when no PR was open at the last quit. The repositories themselves
 * are managed from the sidebar's Repositories button.
 *
 * Each repository's list shows its last loaded PRs at once (offline too) and refreshes from
 * GitHub; Refresh (or ⌘R) refreshes them all. ⌘F focuses the filter; Esc clears it.
 */
import clsx from "clsx";
import { usePreference } from "./diff/preferences";
import { useMemo, useRef, useState, type ReactNode } from "react";
import type { FollowedPr, Repository, RepositoryId } from "../lib/core";
import type { FollowMany } from "./prs/followStack";
import { RefreshIcon } from "./prs/icons";
import { ListFilterToggles, PullRequestList, useListFilters } from "./prs/PullRequestList";
import { useScrollAnchor } from "./scrollAnchor";
import { FilterBox, useFilterShortcut } from "./FilterBox";
import { Button, Kbd } from "./ui";

export function HomeView({
  repositories,
  active,
  banner,
  followedNumbersOf,
  onFollow,
  onFollowMany,
  onOpenPr,
  onOpenRepository,
  onListLoaded,
  onError,
  onFollowedByAssignment,
  onUnfollow,
  onClearReview,
}: {
  repositories: Repository[];
  /** On screen: ⌘F and ⌘R work. */
  active: boolean;
  banner?: ReactNode;
  followedNumbersOf: (repositoryId: RepositoryId) => ReadonlySet<number>;
  /** Resolves to whether it followed. */
  onFollow: (repositoryId: RepositoryId, number: number) => Promise<boolean>;
  onFollowMany: (repositoryId: RepositoryId, ...rest: Parameters<FollowMany>) => Promise<void>;
  onOpenPr: (repositoryId: RepositoryId, number: number) => void;
  onOpenRepository: (repositoryId: RepositoryId) => void;
  onListLoaded?: () => void;
  onError: (error: unknown) => void;
  onFollowedByAssignment: (pr: FollowedPr) => void;
  onUnfollow: (repositoryId: RepositoryId, number: number) => void;
  onClearReview: (repositoryId: RepositoryId, number: number) => void;
}) {
  const filters = useListFilters();
  // Remembered on this Mac, like the filter toggles.
  const [query, setQuery] = usePreference("home.query", "");
  const [refreshKey, setRefreshKey] = useState(0);
  /** Repositories whose list is refreshing from GitHub now: Refresh spins while there are any. */
  const [refreshing, setRefreshing] = useState<ReadonlySet<RepositoryId>>(new Set());
  /** Per repository: how many PRs its list shows now (null while not loaded). */
  const [counts, setCounts] = useState<ReadonlyMap<RepositoryId, number | null>>(new Map());
  const input = useRef<HTMLInputElement>(null);
  // Lists refreshing above what you're reading don't move it.
  const scroller = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  useScrollAnchor(scroller, content);

  // ⌘F: the filter.
  useFilterShortcut(input, active);

  // Stable per repository, so the lists' count effects don't run on every render.
  const countSetters = useMemo(
    () =>
      new Map(
        repositories.map((repository) => [
          repository.id,
          (count: number | null) =>
            setCounts((current) =>
              current.get(repository.id) === count
                ? current
                : new Map(current).set(repository.id, count),
            ),
        ]),
      ),
    [repositories],
  );
  // Stable per repository too.
  const refreshingSetters = useMemo(
    () =>
      new Map(
        repositories.map((repository) => [
          repository.id,
          (busy: boolean) =>
            setRefreshing((current) => {
              if (current.has(repository.id) === busy) return current;
              const next = new Set(current);
              if (busy) next.add(repository.id);
              else next.delete(repository.id);
              return next;
            }),
        ]),
      ),
    [repositories],
  );
  const busy = refreshing.size > 0;
  const filtering =
    query.trim().length > 0 || filters.assigned || filters.unassigned || filters.mine;
  const loaded = repositories.map((repository) => counts.get(repository.id));
  const nothingMatches =
    filtering && loaded.every((count) => count === 0) && loaded.length > 0;
  const total = loaded.reduce<number>((sum, count) => sum + (count ?? 0), 0);

  const searchBox = <FilterBox ref={input} value={query} onChange={setQuery} />;

  return (
    <div className="flex h-full flex-col">
      <header
        data-tauri-drag-region
        className="flex h-11 shrink-0 items-center gap-3 border-b border-separator px-4"
      >
        <h1 className="text-base font-semibold">Home</h1>
      </header>
      {banner}
      <div ref={scroller} className="page-scroll flex-1">
        <div ref={content} className="mx-auto max-w-4xl space-y-6 px-6 py-5">
          <div className="flex flex-wrap items-center gap-3">
            {searchBox}
            <ListFilterToggles />
            {filtering && (
              <span className="text-xs tabular-nums text-subtle">
                {total} matching
              </span>
            )}
            <Button
              className="ml-auto"
              onClick={() => setRefreshKey((key) => key + 1)}
              title={
                busy
                  ? `Refreshing ${refreshing.size} of ${repositories.length} ${repositories.length === 1 ? "repository" : "repositories"}… (⌘R)`
                  : "Refresh (⌘R)"
              }
            >
              <RefreshIcon width={14} height={14} className={clsx(busy && "animate-spin")} />
              Refresh
              <Kbd>⌘R</Kbd>
            </Button>
          </div>
          {nothingMatches && (
            <p className="py-8 text-center text-muted">
              {query.trim()
                ? `No open PR matches “${query.trim()}” with these filters.`
                : "No open PR matches these filters."}
            </p>
          )}
          {repositories.map((repository, at) => (
            <PullRequestList
              key={repository.id}
              repository={repository}
              active={active}
              followedNumbers={followedNumbersOf(repository.id)}
              onFollow={(number) => onFollow(repository.id, number)}
              onFollowMany={(numbers, onProgress) =>
                onFollowMany(repository.id, numbers, onProgress)
              }
              onOpen={(number) => onOpenPr(repository.id, number)}
              onLoaded={onListLoaded}
              onError={onError}
              onFollowedByAssignment={onFollowedByAssignment}
              onUnfollow={(number) => onUnfollow(repository.id, number)}
              onClearReview={(number) => onClearReview(repository.id, number)}
              home={{
                query,
                refreshKey,
                onOpenRepository: () => onOpenRepository(repository.id),
                shortcut: at < 9 ? at + 1 : null,
                onCount: countSetters.get(repository.id),
                onRefreshing: refreshingSetters.get(repository.id),
              }}
            />
          ))}
        </div>
      </div>
    </div>
  );
}
