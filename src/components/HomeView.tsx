/**
 * The home screen: every open PR of every added repository, one section per repository (the same
 * rows, stacks and actions as a repository's list), with a filter on titles, the lists' filter
 * toggles (Show drafts, Only drafts, Awaiting my review, Unassigned, Mine, Approved) and Refresh
 * (spinning while any list refreshes, story 208). It opens from the sidebar's Home button and is
 * where the app starts when no PR was open at the last quit. The repositories themselves are
 * managed from the sidebar's Repositories button.
 *
 * Each repository's list shows its last loaded PRs at once (offline too) and refreshes from
 * GitHub; Refresh (or ⌘R) refreshes them all. ⌘F focuses the filter; Esc clears it. ↑ and ↓
 * move through the PRs of every section, ↵ opens one (story 226).
 *
 * Above everything, summary cards (stories 217, 222): Awaiting my review, Needs review (assigned
 * to nobody), My approved PRs, My drafts, each with how many open PRs of every repository it
 * holds. Clicking one sets the list filters to
 * its own (they show as the blue toggles, each one switched off on its own); clicking it again
 * clears them.
 */
import { CheckCircleIcon, CodeReviewIcon, InboxIcon, IssueDraftIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { usePreference } from "./diff/preferences";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { FollowedPr, Repository, RepositoryId } from "../lib/core";
import type { FollowMany } from "./prs/followStack";
import { RefreshIcon } from "./prs/icons";
import {
  ListFilterToggles,
  PullRequestList,
  narrowingOn,
  useListFilters,
  type ListSummary,
  type NarrowingFilter,
} from "./prs/PullRequestList";
import { useRowNavigation } from "./prs/rowNavigation";
import { useScrollAnchor } from "./scrollAnchor";
import { FilterBox, useFilterShortcut } from "./FilterBox";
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
  /** Per repository: its PRs in each summary card (null while not loaded). */
  const [summaries, setSummaries] = useState<ReadonlyMap<RepositoryId, ListSummary | null>>(
    new Map(),
  );
  /** Per repository: how many PRs its list shows now (null while not loaded). */
  const [counts, setCounts] = useState<ReadonlyMap<RepositoryId, number | null>>(new Map());
  const input = useRef<HTMLInputElement>(null);
  // Lists refreshing above what you're reading don't move it.
  const scroller = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  useScrollAnchor(scroller, content);

  // ⌘F: the filter.
  useFilterShortcut(input, active);
  // ↑↓ through every repository's PRs, ↵ opens one.
  useRowNavigation(content, "home", active);
  // ⌘R: every list, as Refresh does (the lists don't take it themselves on Home).
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const command = event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey;
      if (command && event.key.toLowerCase() === "r") {
        event.preventDefault();
        setRefreshKey((key) => key + 1);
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
  // Stable per repository too.
  const summarySetters = useMemo(
    () =>
      new Map(
        repositories.map((repository) => [
          repository.id,
          (summary: ListSummary | null) =>
            setSummaries((current) =>
              sameSummary(current.get(repository.id) ?? null, summary)
                ? current
                : new Map(current).set(repository.id, summary),
            ),
        ]),
      ),
    [repositories],
  );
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
  const narrowing = narrowingOn(filters);
  const filtering = query.trim().length > 0 || narrowing.size > 0;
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
          <SummaryCards
            repositories={repositories}
            summaries={summaries}
            on={narrowing}
            draftsShown={filters.drafts}
            onPick={(set, showDrafts) => filters.setOnly(set, showDrafts)}
          />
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
                onSummary: summarySetters.get(repository.id),
              }}
            />
          ))}
        </div>
      </div>
    </div>
  );
}

function sameSummary(a: ListSummary | null, b: ListSummary | null): boolean {
  if (a === null || b === null) return a === b;
  return (
    a.myDrafts === b.myDrafts &&
    a.myApproved === b.myApproved &&
    a.awaitingMe === b.awaitingMe &&
    a.unassignedWaiting === b.unassignedWaiting
  );
}

interface SummaryCard {
  id: keyof ListSummary;
  label: string;
  /** In the tooltip. */
  hint: string;
  /** The narrowing filters it sets. */
  filters: readonly NarrowingFilter[];
  /** Show drafts, as it sets it. */
  showDrafts: boolean;
  /** The filter's own toggle icon, so card and toggle read as one. */
  icon: ReactNode;
  /** Its colour: the band along the bottom, and its tint while on (static class names for
   * Tailwind). */
  tone: { bar: string; on: string };
}

const CARDS: readonly SummaryCard[] = [
  {
    id: "awaitingMe",
    label: "Awaiting my review",
    hint: "Assigned to you or your review requested by name, not approved yet (not yours)",
    filters: ["awaiting"],
    showDrafts: true,
    icon: <CodeReviewIcon size={16} />,
    // The "waiting for review" dot's orange.
    tone: { bar: "bg-warning", on: "border-warning/60 bg-warning/10" },
  },
  {
    id: "unassignedWaiting",
    label: "Needs review",
    hint: "Assigned to nobody, not a draft, not approved and no changes requested (not yours): nobody has picked them up",
    // Unassigned and Needs review, drafts hidden.
    filters: ["unassigned", "needsReview"],
    showDrafts: false,
    icon: <InboxIcon size={16} />,
    tone: { bar: "bg-accent", on: "border-accent/60 bg-accent/10" },
  },
  {
    id: "myApproved",
    label: "My approved PRs",
    hint: "PRs you opened that have an approval",
    filters: ["mine", "approved"],
    showDrafts: true,
    icon: <CheckCircleIcon size={16} />,
    tone: { bar: "bg-success", on: "border-success/60 bg-success/10" },
  },
  {
    id: "myDrafts",
    label: "My drafts",
    hint: "Draft PRs you opened",
    filters: ["mine", "draftsOnly"],
    showDrafts: true,
    icon: <IssueDraftIcon size={16} />,
    // Drafts are grey, as GitHub shows them.
    tone: { bar: "bg-fg/35", on: "border-fg/30 bg-fg/[0.06]" },
  },
];

/** The summary cards: a count each, across every repository; clicking sets the filters. */
function SummaryCards({
  repositories,
  summaries,
  on,
  draftsShown,
  onPick,
}: {
  repositories: Repository[];
  summaries: ReadonlyMap<RepositoryId, ListSummary | null>;
  /** The narrowing filters on now. */
  on: ReadonlySet<NarrowingFilter>;
  draftsShown: boolean;
  onPick: (filters: ReadonlySet<NarrowingFilter>, showDrafts: boolean) => void;
}) {
  const loaded = repositories.map((repository) => summaries.get(repository.id) ?? null);
  const known = loaded.filter((summary): summary is ListSummary => summary !== null);
  const total = (id: keyof ListSummary) =>
    known.length === 0 ? null : known.reduce((sum, summary) => sum + summary[id], 0);
  return (
    <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
      {CARDS.map((card) => {
        const active =
          draftsShown === card.showDrafts &&
          card.filters.length === on.size &&
          card.filters.every((filter) => on.has(filter));
        const count = total(card.id);
        return (
          <button
            key={card.id}
            type="button"
            aria-pressed={active}
            aria-label={`${card.label}: ${count ?? "not loaded"}`}
            title={
              active
                ? `${card.hint}\nClick to clear the filters`
                : `${card.hint}\nClick to filter the lists to them`
            }
            onClick={() =>
              active ? onPick(new Set(), true) : onPick(new Set(card.filters), card.showDrafts)
            }
            className={clsx(
              "relative flex flex-col items-start overflow-hidden rounded-xl border px-5 pb-8 pt-5 text-left transition-colors",
              active
                ? card.tone.on
                : "border-separator bg-raised hover:border-fg/20 hover:bg-fg/[0.03]",
              focusRing,
            )}
          >
            <span className="flex items-center gap-2 text-[13px] font-medium text-muted">
              <span className="text-fg/80">{card.icon}</span>
              {card.label}
            </span>
            <span
              className={clsx(
                "mt-7 text-[28px] font-semibold leading-none tabular-nums",
                count ? "text-fg" : "text-subtle",
              )}
            >
              {count ?? "–"}
            </span>
            {/* Its colour, a band along the bottom. */}
            <span
              aria-hidden="true"
              className={clsx("absolute inset-x-0 bottom-0 h-2.5", card.tone.bar)}
            />
          </button>
        );
      })}
    </div>
  );
}
