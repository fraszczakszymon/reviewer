import clsx from "clsx";
import { useEffect, useState } from "react";
import {
  core,
  type FollowedPr,
  type PrStackNode,
  type PullRequestRow,
  type ReviewStatus,
} from "../../lib/core";
import { focusRing } from "../ui";
import { FollowEye, batchProgress, stackNumbers, type FollowMany } from "./followStack";
import { PR_LIST_REFRESHED, announceListRefreshed } from "./listEvents";
import { REVIEW_LABEL, ReviewMark } from "./ReviewMark";

/** Wiring for the breadcrumb's followed / unfollowed PRs. */
export interface StackLinks {
  /** Numbers followed in this PR's repository. */
  followedNumbers: ReadonlySet<number>;
  /** Opens a followed PR. */
  onOpen: (number: number) => void;
  onFollow: (number: number) => Promise<void>;
  /** Follows several PRs in sequence (⌘-click on Follow: the whole stack). */
  onFollowMany?: FollowMany;
  /** A followed PR of this repository (its review status is the sync's, the freshest). */
  followedOf?: (number: number) => FollowedPr | null;
}

interface Stack {
  baseRefName: string;
  root: PrStackNode;
  /** The cached list's rows, for each PR's review status. */
  rows: ReadonlyMap<number, PullRequestRow>;
}

/** Where a PR of the stack stands with its reviewers; null when unknown. */
type StatusOf = (number: number) => ReviewStatus | null;

/** Repositories whose list the breadcrumb refreshed this session for missing review statuses. */
const refreshedForStatus = new Set<number>();

/**
 * Finds the stack containing the PR in the *cached* list of every open PR (`pullRequestList`
 * reads the last loaded list, the one the repository's PR tab and Home show), read again whenever
 * a list of the repository refreshes. A list cached before PRs carried their review status is
 * refreshed once (R3, R11), so the stack's statuses show.
 */
function useCachedStack(pr: FollowedPr): Stack | null {
  const [stack, setStack] = useState<Stack | null>(null);
  const [version, setVersion] = useState(0);
  const repositoryId = pr.repositoryId;
  useEffect(() => {
    const onRefreshed = (event: Event) => {
      if ((event as CustomEvent<number>).detail === repositoryId) setVersion((n) => n + 1);
    };
    window.addEventListener(PR_LIST_REFRESHED, onRefreshed);
    return () => window.removeEventListener(PR_LIST_REFRESHED, onRefreshed);
  }, [repositoryId]);
  useEffect(() => {
    let cancelled = false;
    core.pullRequestList(repositoryId, "allOpen").then(
      (list) => {
        if (cancelled) return;
        const found = list.stacks.find((s) => contains(s.root, pr.number));
        setStack(
          found
            ? { ...found, rows: new Map(list.pullRequests.map((row) => [row.number, row])) }
            : null,
        );
        const unknown =
          found &&
          stackNumbers(found.root).some(
            (number) => list.pullRequests.find((row) => row.number === number)?.reviewStatus == null,
          );
        if (unknown && !refreshedForStatus.has(repositoryId)) {
          refreshedForStatus.add(repositoryId);
          core
            .refreshPullRequestList(repositoryId, "allOpen")
            .then(() => announceListRefreshed(repositoryId), () => {});
        }
      },
      () => {
        if (!cancelled) setStack(null);
      },
    );
    return () => {
      cancelled = true;
    };
    // The PR's base can change on a sync, which may also have refreshed the cached list.
  }, [repositoryId, pr.number, pr.baseRefName, pr.lastSyncedAt, version]);
  return stack;
}

function contains(node: PrStackNode, number: number): boolean {
  return (
    node.number === number ||
    node.children.some((child) => contains(child, number))
  );
}

/** Root → current, as the chain of ancestors. */
function pathTo(node: PrStackNode, number: number): PrStackNode[] | null {
  if (node.number === number) return [node];
  for (const child of node.children) {
    const rest = pathTo(child, number);
    if (rest) return [node, ...rest];
  }
  return null;
}

function findNode(node: PrStackNode, number: number): PrStackNode | null {
  if (node.number === number) return node;
  for (const child of node.children) {
    const found = findNode(child, number);
    if (found) return found;
  }
  return null;
}

/**
 * `main ← #1960 ← #1961 ← …`: base branch, the PRs below this one, this one (highlighted), and
 * the PRs stacked on it. Where the stack branches, the children are listed as alternatives.
 * With no cached stack data it falls back to `base ← #N`. Each PR shows where it stands with its
 * reviewers (as the sidebar does): this one from the sync, the others from the cached list.
 */
export function StackBreadcrumb({
  pr,
  links,
}: {
  pr: FollowedPr;
  links?: StackLinks;
}) {
  const stack = useCachedStack(pr);
  const path = stack ? pathTo(stack.root, pr.number) : null;
  const current = stack ? findNode(stack.root, pr.number) : null;

  const base = path && stack ? stack.baseRefName : pr.baseRefName;
  const ancestors = path ? path.slice(0, -1).map((n) => n.number) : [];
  // A followed PR's status is the sync's (the freshest); the others', the cached list's.
  const statusOf: StatusOf = (number) => {
    const followed = number === pr.number ? pr : (links?.followedOf?.(number) ?? null);
    if (followed && followed.state !== "open") return null;
    return followed?.reviewStatus ?? stack?.rows.get(number)?.reviewStatus ?? null;
  };

  return (
    <nav
      aria-label="Stack"
      className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5 font-mono text-xs"
    >
      <span className="text-subtle">{base}</span>
      {ancestors.map((number) => (
        <Entry
          key={number}
          number={number}
          current={pr.number}
          links={links}
          stack={stack}
          statusOf={statusOf}
        />
      ))}
      <Entry
        number={pr.number}
        current={pr.number}
        links={links}
        stack={stack}
        statusOf={statusOf}
      />
      {current && (
        <Descendants
          children={current.children}
          current={pr.number}
          links={links}
          stack={stack}
          statusOf={statusOf}
        />
      )}
    </nav>
  );
}

function Descendants({
  children,
  current,
  links,
  stack,
  statusOf,
}: {
  children: PrStackNode[];
  current: number;
  links?: StackLinks;
  stack: Stack | null;
  statusOf: StatusOf;
}) {
  if (children.length === 0) return null;
  if (children.length === 1) {
    const [child] = children;
    return (
      <>
        <Entry
          number={child.number}
          current={current}
          links={links}
          stack={stack}
          statusOf={statusOf}
        />
        <Descendants
          children={child.children}
          current={current}
          links={links}
          stack={stack}
          statusOf={statusOf}
        />
      </>
    );
  }
  return (
    <>
      <Arrow />
      <span className="inline-flex flex-wrap items-center gap-x-1.5 rounded border border-separator px-1">
        {children.map((child, index) => (
          <span key={child.number} className="inline-flex items-center gap-1.5">
            {index > 0 && <span className="text-subtle">|</span>}
            <Entry
              number={child.number}
              current={current}
              links={links}
              stack={stack}
              statusOf={statusOf}
              bare
            />
            <Descendants
              children={child.children}
              current={current}
              links={links}
              stack={stack}
              statusOf={statusOf}
            />
          </span>
        ))}
      </span>
    </>
  );
}

function Arrow() {
  return (
    <span aria-hidden="true" className="text-subtle">
      ←
    </span>
  );
}

function Entry({
  number,
  current,
  links,
  stack,
  statusOf,
  bare = false,
}: {
  number: number;
  current: number;
  links?: StackLinks;
  stack: Stack | null;
  statusOf: StatusOf;
  /** No leading arrow (inside a branching group). */
  bare?: boolean;
}) {
  const [following, setFollowing] = useState<string | null>(null);
  const isCurrent = number === current;
  const isFollowed = links?.followedNumbers.has(number) ?? false;

  // Every open PR of the stack that isn't followed yet.
  const pending = stack
    ? stackNumbers(stack.root).filter(
        (n) => !(links?.followedNumbers.has(n) ?? false),
      )
    : [number];
  const stackSize = pending.length;
  const status = statusOf(number);
  const mark = status && <ReviewMark status={status} size={12} />;
  const statusText = status ? ` · ${REVIEW_LABEL[status]}` : "";

  const follow = async (wholeStack: boolean) => {
    if (!links || following) return;
    try {
      if (wholeStack && stackSize > 1 && links.onFollowMany) {
        setFollowing(batchProgress(0, stackSize));
        await links.onFollowMany(pending, (done, total) =>
          setFollowing(batchProgress(done, total)),
        );
      } else {
        setFollowing("Following…");
        await links.onFollow(number);
      }
    } finally {
      setFollowing(null);
    }
  };

  return (
    <>
      {!bare && <Arrow />}
      {isCurrent ? (
        <span
          aria-current="page"
          title={status ? REVIEW_LABEL[status] : undefined}
          className="inline-flex items-center gap-1 rounded bg-accent/15 px-1 font-semibold text-accent"
        >
          #{number}
          {mark}
        </span>
      ) : isFollowed && links ? (
        <button
          type="button"
          onClick={() => links.onOpen(number)}
          title={`Open #${number}${statusText}`}
          className={clsx(
            "group inline-flex items-center gap-1 rounded px-1 text-fg underline-offset-2",
            focusRing,
          )}
        >
          <span className="group-hover:underline">#{number}</span>
          {mark}
        </button>
      ) : (
        <span
          className="inline-flex items-center gap-1 text-muted"
          title={status ? REVIEW_LABEL[status] : undefined}
        >
          #{number}
          {mark}
          {links && (
            <FollowEye
              number={number}
              followed={false}
              size={12}
              stackSize={links.onFollowMany ? stackSize : 1}
              progress={following}
              disabled={following !== null}
              onFollow={(wholeStack) => void follow(wholeStack)}
            />
          )}
        </span>
      )}
    </>
  );
}
