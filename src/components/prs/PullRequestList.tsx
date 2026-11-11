import clsx from "clsx";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  CoreError,
  core,
  errorMessage,
  type CiSummary,
  type FollowedPr,
  type PrFilter,
  type PrStackNode,
  type PullRequestList as List,
  type PullRequestRow,
  type Repository,
} from "../../lib/core";
import { PullRequestIcon, WarningIcon } from "../icons";
import { Badge, Button, Kbd, RichText, focusRing } from "../ui";
import {
  absoluteTime,
  branches,
  describeCi,
  relativeTime,
  revisionName,
  useNow,
} from "./format";
import { CheckIcon, CrossIcon, DotIcon, PinIcon, RefreshIcon } from "./icons";
import {
  followTooltip,
  stackNumbers,
  useCommandHeld,
  type FollowMany,
} from "./followStack";
import { useFollowedPrsOf } from "./sync";

const FILTERS: {
  value: PrFilter;
  label: string;
  hint: string;
  empty: string;
}[] = [
  {
    value: "reviewRequested",
    label: "Review requested",
    hint: "Your review was requested, directly or from one of your teams",
    empty: "No open PRs are waiting for your review.",
  },
  {
    value: "mine",
    label: "Mine",
    hint: "PRs you opened",
    empty: "You have no open PRs here.",
  },
  {
    value: "involvesMe",
    label: "Involves me",
    hint: "PRs you opened, were asked to review, are assigned to, were mentioned in or commented on",
    empty: "No open PRs involve you.",
  },
  {
    value: "allOpen",
    label: "All open",
    hint: "Every open PR",
    empty: "No open PRs.",
  },
];

const FILTER_KEY = "reviewer.prList.filter";

function storedFilter(): PrFilter {
  try {
    const stored = localStorage.getItem(FILTER_KEY);
    const known = FILTERS.find((filter) => filter.value === stored);
    if (known) return known.value;
  } catch {
    // Storage unavailable: use the default.
  }
  return "reviewRequested";
}

interface Problem {
  offline: boolean;
  message: string;
}

/**
 * The repository's open PRs (R3/R4 with CI from R11), stacks shown as trees. Shows the last
 * loaded list right away (also offline), then refreshes it from GitHub. Refresh: button or ⌘R.
 */
export function PullRequestList({
  repository,
  followedNumbers,
  onFollow,
  onFollowMany,
  onOpen,
  onLoaded,
}: {
  repository: Repository;
  /** PRs of this repository that are followed. */
  followedNumbers: ReadonlySet<number>;
  /** Follows a PR; resolves once done (failures are reported by the caller). */
  onFollow: (number: number) => Promise<void>;
  /** Follows several PRs in sequence (a whole stack), reporting progress. */
  onFollowMany: FollowMany;
  /** Opens a followed PR. */
  onOpen: (number: number) => void;
  /** Called after each successful refresh. */
  onLoaded?: () => void;
}) {
  const [filter, setFilter] = useState<PrFilter>(storedFilter);
  const [list, setList] = useState<List | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [following, setFollowing] = useState<ReadonlySet<number>>(
    () => new Set(),
  );
  // A stack being followed: its PRs and how far it is.
  const [batch, setBatch] = useState<{
    numbers: number[];
    done: number;
  } | null>(null);
  const latestRequest = useRef(0);
  const onLoadedRef = useRef(onLoaded);
  onLoadedRef.current = onLoaded;
  const now = useNow();

  const refresh = useCallback(async () => {
    const request = ++latestRequest.current;
    setRefreshing(true);
    try {
      const fresh = await core.refreshPullRequestList(repository.id, filter);
      if (request !== latestRequest.current) return;
      setList(fresh);
      setProblem(null);
      onLoadedRef.current?.();
    } catch (error) {
      if (request !== latestRequest.current) return;
      setProblem({
        offline: error instanceof CoreError && error.code === "offline",
        message: errorMessage(error),
      });
    } finally {
      if (request === latestRequest.current) setRefreshing(false);
    }
  }, [repository.id, filter]);

  // The last loaded list first (instant, works offline), then a refresh from GitHub.
  useEffect(() => {
    let current = true;
    setList(null);
    setProblem(null);
    core.pullRequestList(repository.id, filter).then(
      (cached) => {
        if (current) setList((shown) => shown ?? cached);
      },
      () => {},
    );
    void refresh();
    return () => {
      current = false;
    };
  }, [repository.id, filter, refresh]);

  // ⌘R refreshes while the list is on screen.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const command =
        event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey;
      if (command && event.key.toLowerCase() === "r") {
        event.preventDefault();
        void refresh();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [refresh]);

  const chooseFilter = (value: PrFilter) => {
    setFilter(value);
    try {
      localStorage.setItem(FILTER_KEY, value);
    } catch {
      // Not remembered; fine.
    }
  };

  const follow = async (number: number) => {
    setFollowing((current) => new Set(current).add(number));
    try {
      await onFollow(number);
    } finally {
      setFollowing((current) => {
        const next = new Set(current);
        next.delete(number);
        return next;
      });
    }
  };

  const followStack = async (numbers: number[]) => {
    if (batch) return;
    setBatch({ numbers, done: 0 });
    try {
      await onFollowMany(numbers, (done) => setBatch({ numbers, done }));
    } finally {
      setBatch(null);
    }
  };

  const byNumber = useMemo(
    () => new Map(list?.pullRequests.map((pr) => [pr.number, pr]) ?? []),
    [list],
  );
  // New revisions and merged/closed state of followed PRs, kept current by the background sync.
  const followedPrs = useFollowedPrsOf(repository.id);
  const filterInfo = FILTERS.find((f) => f.value === filter) ?? FILTERS[0];
  const loadedAt = list?.loadedAt ?? null;

  return (
    <section aria-labelledby="pull-requests">
      <div className="flex items-center gap-2">
        <h2 id="pull-requests" className="text-sm font-semibold text-muted">
          Pull requests
        </h2>
        <span
          className="ml-auto text-xs text-subtle"
          title={loadedAt ? absoluteTime(loadedAt) : undefined}
        >
          {refreshing
            ? "Loading…"
            : loadedAt
              ? `Loaded ${relativeTime(loadedAt, now)}`
              : "Not loaded yet"}
        </span>
        <Button
          onClick={() => void refresh()}
          disabled={refreshing}
          title="Refresh (⌘R)"
        >
          <RefreshIcon
            width={14}
            height={14}
            className={clsx(refreshing && "animate-spin")}
          />
          Refresh
          <Kbd>⌘R</Kbd>
        </Button>
      </div>

      <div
        role="radiogroup"
        aria-label="Show"
        className="mt-2 inline-flex rounded-md border border-separator bg-fg/[0.03] p-0.5"
      >
        {FILTERS.map((option) => (
          <button
            key={option.value}
            type="button"
            role="radio"
            aria-checked={filter === option.value}
            title={option.hint}
            onClick={() => chooseFilter(option.value)}
            className={clsx(
              "h-6 rounded px-2.5 text-sm",
              filter === option.value
                ? "bg-raised font-medium text-fg shadow-sm"
                : "text-muted hover:text-fg",
              focusRing,
            )}
          >
            {option.label}
          </button>
        ))}
      </div>

      {problem && (
        <ProblemNotice problem={problem} loadedAt={loadedAt} now={now} />
      )}
      {list?.warning && (
        <p className="mt-2 flex items-center gap-1.5 text-sm text-muted">
          <WarningIcon
            width={14}
            height={14}
            className="shrink-0 text-warning"
          />
          {list.warning}
        </p>
      )}

      <div className="mt-2 rounded-lg border border-separator">
        {list === null || (list.loadedAt === null && refreshing) ? (
          <Placeholder>Loading pull requests…</Placeholder>
        ) : list.loadedAt === null ? (
          <Placeholder>
            {problem ? "The list hasn't been loaded yet." : "Not loaded yet."}
          </Placeholder>
        ) : list.pullRequests.length === 0 ? (
          <Placeholder>{filterInfo.empty}</Placeholder>
        ) : (
          <ul
            className="divide-y divide-separator"
            aria-label={`${filterInfo.label} PRs`}
          >
            {list.stacks.map((stack) => (
              <li key={stack.root.number}>
                <ul>
                  {flatten(stack.root).map(({ number, depth }) => {
                    const pr = byNumber.get(number);
                    if (!pr) return null;
                    // The open PRs of this stack that aren't followed yet.
                    const pending = stackNumbers(stack.root).filter(
                      (n) => !followedNumbers.has(n),
                    );
                    const position = batch ? batch.numbers.indexOf(number) : -1;
                    return (
                      <li key={number}>
                        <PrRow
                          pr={pr}
                          depth={depth}
                          followed={followedNumbers.has(number)}
                          followedPr={followedPrs.get(number) ?? null}
                          following={following.has(number)}
                          progress={
                            batch && position >= 0
                              ? `Following ${Math.min(batch.done + 1, batch.numbers.length)}/${batch.numbers.length}…`
                              : null
                          }
                          busy={batch !== null}
                          isRoot={depth === 0}
                          stackSize={pending.length}
                          now={now}
                          onFollow={() => void follow(number)}
                          onFollowStack={() => void followStack(pending)}
                          onOpen={() => onOpen(number)}
                        />
                      </li>
                    );
                  })}
                </ul>
              </li>
            ))}
          </ul>
        )}
      </div>
      {list && list.pullRequests.some((pr) => !pr.matchesFilter) && (
        <p className="mt-2 text-xs text-subtle">
          Dimmed PRs don't match the filter; they're shown because a matching PR
          is stacked on them.
        </p>
      )}
    </section>
  );
}

function flatten(
  node: PrStackNode,
  depth = 0,
): { number: number; depth: number }[] {
  return [
    { number: node.number, depth },
    ...node.children.flatMap((c) => flatten(c, depth + 1)),
  ];
}

function PrRow({
  pr,
  depth,
  followed,
  followedPr,
  following,
  progress,
  busy,
  isRoot,
  stackSize,
  now,
  onFollow,
  onFollowStack,
  onOpen,
}: {
  pr: PullRequestRow;
  depth: number;
  followed: boolean;
  /** What's stored about it when followed: new revisions, merged or closed. */
  followedPr: FollowedPr | null;
  following: boolean;
  /** "Following 2/4…" while this PR's stack is being followed. */
  progress: string | null;
  /** Some stack is being followed. */
  busy: boolean;
  isRoot: boolean;
  /** Unfollowed PRs in this PR's stack (this one included). */
  stackSize: number;
  now: number;
  onFollow: () => void;
  onFollowStack: () => void;
  onOpen: () => void;
}) {
  const { base, head } = branches(pr);
  const commandHeld = useCommandHeld();
  return (
    <div
      className={clsx(
        "group flex items-center gap-2 py-2 pr-3",
        !pr.matchesFilter && "opacity-55",
      )}
      style={{ paddingLeft: 12 + depth * 22 }}
    >
      {depth > 0 && (
        <span aria-hidden="true" className="-ml-1 shrink-0 text-subtle">
          ↳
        </span>
      )}
      <PullRequestIcon
        className={clsx(
          "shrink-0",
          pr.isDraft ? "text-subtle" : "text-success",
        )}
      />
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-1.5">
          {followed ? (
            <button
              type="button"
              onClick={onOpen}
              title={`Open #${pr.number}`}
              className={clsx(
                "truncate text-left font-medium hover:underline",
                focusRing,
              )}
            >
              {pr.title}
            </button>
          ) : (
            <span className="selectable truncate font-medium">{pr.title}</span>
          )}
          <span className="shrink-0 text-muted">#{pr.number}</span>
          {pr.isDraft && <Badge>Draft</Badge>}
          {followed && (
            <Badge tone="accent">
              <PinIcon width={11} height={11} />
              Following
            </Badge>
          )}
          {followed &&
            followedPr?.hasNewRevision &&
            !followedPr.refsDeletedAt && (
              <span
                title={`Revision ${revisionName(followedPr.latest, followedPr.pinnedRevision)} is available; you're reviewing revision ${revisionName(followedPr.pinnedRevision, followedPr.latest)}`}
              >
                <Badge tone="warning">New revision</Badge>
              </span>
            )}
          {followed && followedPr && followedPr.state !== "open" && (
            <Badge>{followedPr.state === "merged" ? "Merged" : "Closed"}</Badge>
          )}
        </div>
        <div className="mt-0.5 flex min-w-0 items-center gap-1.5 text-xs text-muted">
          <span className="shrink-0">{pr.author?.login ?? "ghost"}</span>
          <span aria-hidden="true">·</span>
          <span className="truncate font-mono" title={`${head} into ${base}`}>
            {base} ← {head}
          </span>
          <span aria-hidden="true">·</span>
          <span className="shrink-0" title={absoluteTime(pr.updatedAt)}>
            updated {relativeTime(pr.updatedAt, now)}
          </span>
        </div>
      </div>
      <CiIndicator ci={pr.ci} />
      {followed ? (
        <Button
          onClick={onOpen}
          className="opacity-0 focus-visible:opacity-100 group-hover:opacity-100"
        >
          Open
        </Button>
      ) : (
        <>
          {isRoot && stackSize > 1 && !progress && (
            <Button
              onClick={onFollowStack}
              disabled={busy}
              title={`Follow the whole stack (${stackSize} PRs)`}
              className="h-6 px-1.5 text-xs font-normal text-muted opacity-0 focus-visible:opacity-100 group-hover:opacity-100"
            >
              Follow stack ({stackSize})
            </Button>
          )}
          <Button
            onClick={(event) =>
              event.metaKey && stackSize > 1 ? onFollowStack() : onFollow()
            }
            disabled={following || busy}
            title={followTooltip(pr.number, stackSize)}
            className={clsx(
              !following &&
                !progress &&
                "opacity-0 focus-visible:opacity-100 group-hover:opacity-100",
            )}
          >
            {progress ??
              (following
                ? "Following…"
                : commandHeld && stackSize > 1
                  ? `Follow stack (${stackSize})`
                  : "Follow")}
          </Button>
        </>
      )}
    </div>
  );
}

function CiIndicator({ ci }: { ci: CiSummary | null }) {
  if (!ci) return <span className="w-3.5 shrink-0" aria-hidden="true" />;
  const label = describeCi(ci);
  const [Icon, tone] =
    ci.state === "success"
      ? [CheckIcon, "text-success"]
      : ci.state === "failure" || ci.state === "error"
        ? [CrossIcon, "text-danger"]
        : [DotIcon, "text-warning"];
  return (
    <span
      title={label}
      aria-label={label}
      role="img"
      className={clsx("shrink-0", tone)}
    >
      <Icon width={14} height={14} />
    </span>
  );
}

function ProblemNotice({
  problem,
  loadedAt,
  now,
}: {
  problem: Problem;
  loadedAt: string | null;
  now: number;
}) {
  const message =
    problem.offline && loadedAt
      ? `${problem.message} Showing the list loaded ${relativeTime(loadedAt, now)}.`
      : problem.message;
  return (
    <div
      role="status"
      className={clsx(
        "mt-2 flex items-start gap-2 rounded-md border px-3 py-2 text-sm",
        problem.offline
          ? "border-separator bg-fg/[0.03] text-muted"
          : "border-danger/30 bg-danger/5",
      )}
    >
      <WarningIcon
        width={14}
        height={14}
        className={clsx(
          "mt-px shrink-0",
          problem.offline ? "text-subtle" : "text-danger",
        )}
      />
      <p className="selectable">
        <RichText text={message} />
      </p>
    </div>
  );
}

function Placeholder({ children }: { children: string }) {
  return (
    <div className="flex flex-col items-center px-6 py-10 text-center">
      <PullRequestIcon width={24} height={24} className="text-subtle" />
      <p className="mt-2 text-muted">{children}</p>
    </div>
  );
}
