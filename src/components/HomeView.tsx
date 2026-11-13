/**
 * The home screen: every open PR of every added repository, one section per repository (the same
 * rows, stacks and actions as a repository's list), with a filter on titles. It opens from the
 * sidebar's Home button and is where the app starts when no PR was open at the last quit.
 *
 * Each repository's list shows its last loaded PRs at once (offline too) and refreshes from
 * GitHub; Refresh (or ⌘R) refreshes them all. ⌘F focuses the filter; Esc clears it.
 */
import { SearchIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { FollowedPr, Repository, RepositoryId } from "../lib/core";
import type { FollowMany } from "./prs/followStack";
import { RefreshIcon } from "./prs/icons";
import { PullRequestList, ShowDraftsSwitch } from "./prs/PullRequestList";
import { useScrollAnchor } from "./scrollAnchor";
import { Button, Kbd, focusRing } from "./ui";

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
}: {
  repositories: Repository[];
  /** On screen: ⌘F and ⌘R work. */
  active: boolean;
  banner?: ReactNode;
  followedNumbersOf: (repositoryId: RepositoryId) => ReadonlySet<number>;
  onFollow: (repositoryId: RepositoryId, number: number) => Promise<void>;
  onFollowMany: (repositoryId: RepositoryId, ...rest: Parameters<FollowMany>) => Promise<void>;
  onOpenPr: (repositoryId: RepositoryId, number: number) => void;
  onOpenRepository: (repositoryId: RepositoryId) => void;
  onListLoaded?: () => void;
  onError: (error: unknown) => void;
  onFollowedByAssignment: (pr: FollowedPr) => void;
  onUnfollow: (repositoryId: RepositoryId, number: number) => void;
}) {
  const [query, setQuery] = useState("");
  const [refreshKey, setRefreshKey] = useState(0);
  /** Per repository: how many PRs its list shows now (null while not loaded). */
  const [counts, setCounts] = useState<ReadonlyMap<RepositoryId, number | null>>(new Map());
  const input = useRef<HTMLInputElement>(null);
  // Lists refreshing above what you're reading don't move it.
  const scroller = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  useScrollAnchor(scroller, content);

  // ⌘F: the filter.
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const command = event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey;
      if (command && event.key.toLowerCase() === "f") {
        event.preventDefault();
        input.current?.focus();
        input.current?.select();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active]);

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
  const filtering = query.trim().length > 0;
  const loaded = repositories.map((repository) => counts.get(repository.id));
  const nothingMatches =
    filtering && loaded.every((count) => count === 0) && loaded.length > 0;
  const total = loaded.reduce<number>((sum, count) => sum + (count ?? 0), 0);

  const clear = useCallback(() => setQuery(""), []);

  return (
    <div className="flex h-full flex-col">
      <header
        data-tauri-drag-region
        className="flex h-11 shrink-0 items-center gap-3 border-b border-separator px-4"
      >
        <h1 className="text-base font-semibold">Home</h1>
        <span className="text-xs tabular-nums text-subtle">
          {total} open {total === 1 ? "PR" : "PRs"}
          {filtering && " matching"}
        </span>
        <label
          className={clsx(
            "ml-auto flex h-7 w-80 items-center gap-1.5 rounded-md border border-separator bg-raised px-2",
            "focus-within:border-accent/60",
          )}
        >
          <SearchIcon size={13} className="shrink-0 text-subtle" />
          <input
            ref={input}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.preventDefault();
                if (query) clear();
                else input.current?.blur();
              }
            }}
            placeholder="Filter by title or #number"
            aria-label="Filter pull requests by title or number"
            spellCheck={false}
            className="min-w-0 flex-1 bg-transparent text-sm outline-none placeholder:text-subtle"
          />
          {query ? (
            <button
              type="button"
              onClick={clear}
              aria-label="Clear the filter"
              className={clsx("rounded px-1 text-xs text-muted hover:text-fg", focusRing)}
            >
              Clear
            </button>
          ) : (
            <Kbd>⌘F</Kbd>
          )}
        </label>
        <ShowDraftsSwitch />
        <Button onClick={() => setRefreshKey((key) => key + 1)} title="Refresh every list (⌘R)">
          <RefreshIcon width={14} height={14} />
          Refresh
        </Button>
      </header>
      {banner}
      <div ref={scroller} className="flex-1 overflow-y-auto">
        <div ref={content} className="mx-auto max-w-4xl space-y-6 px-6 py-5">
          {nothingMatches && (
            <p className="py-8 text-center text-muted">
              No open PR matches “{query.trim()}”.
            </p>
          )}
          {repositories.map((repository) => (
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
              home={{
                query,
                refreshKey,
                onOpenRepository: () => onOpenRepository(repository.id),
                onCount: countSetters.get(repository.id),
              }}
            />
          ))}
        </div>
      </div>
    </div>
  );
}
