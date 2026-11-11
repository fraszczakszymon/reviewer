import clsx from "clsx";
import { useEffect, useState } from "react";
import { core, type FollowedPr, type PrFilter, type PrStackNode } from "../../lib/core";
import { Button, focusRing } from "../ui";

/** Wiring for the breadcrumb's followed / unfollowed PRs. */
export interface StackLinks {
  /** Numbers followed in this PR's repository. */
  followedNumbers: ReadonlySet<number>;
  /** Opens a followed PR in a tab (or focuses its tab). */
  onOpen: (number: number) => void;
  onFollow: (number: number) => Promise<void>;
}

interface Stack {
  baseRefName: string;
  root: PrStackNode;
}

const FILTERS: PrFilter[] = ["reviewRequested", "mine", "involvesMe", "allOpen"];

/**
 * Finds the stack containing the PR in the *cached* PR lists (no network: `pullRequestList` reads
 * the last loaded list). The list filters differ in what they include, so the first filter whose
 * list has the PR in a stack wins; the repository view's stored filter is tried first.
 */
function useCachedStack(pr: FollowedPr): Stack | null {
  const [stack, setStack] = useState<Stack | null>(null);
  useEffect(() => {
    let cancelled = false;
    (async () => {
      const stored = readStoredFilter();
      const order = stored ? [stored, ...FILTERS.filter((f) => f !== stored)] : FILTERS;
      for (const filter of order) {
        try {
          const list = await core.pullRequestList(pr.repositoryId, filter);
          const found = list.stacks.find((s) => contains(s.root, pr.number));
          if (found) {
            if (!cancelled) setStack(found);
            return;
          }
        } catch {
          // No cached list for this filter; try the next.
        }
      }
      if (!cancelled) setStack(null);
    })();
    return () => {
      cancelled = true;
    };
    // The PR's base can change on a sync, which may also have refreshed the cached lists.
  }, [pr.repositoryId, pr.number, pr.baseRefName, pr.lastSyncedAt]);
  return stack;
}

// Same key as the PR list's filter picker.
function readStoredFilter(): PrFilter | null {
  try {
    const stored = localStorage.getItem("reviewer.prList.filter");
    return FILTERS.find((f) => f === stored) ?? null;
  } catch {
    return null;
  }
}

function contains(node: PrStackNode, number: number): boolean {
  return node.number === number || node.children.some((child) => contains(child, number));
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
 * With no cached stack data it falls back to `base ← #N`.
 */
export function StackBreadcrumb({ pr, links }: { pr: FollowedPr; links?: StackLinks }) {
  const stack = useCachedStack(pr);
  const path = stack ? pathTo(stack.root, pr.number) : null;
  const current = stack ? findNode(stack.root, pr.number) : null;

  const base = path && stack ? stack.baseRefName : pr.baseRefName;
  const ancestors = path ? path.slice(0, -1).map((n) => n.number) : [];

  return (
    <nav
      aria-label="Stack"
      className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5 font-mono text-xs"
    >
      <span className="text-subtle">{base}</span>
      {ancestors.map((number) => (
        <Entry key={number} number={number} current={pr.number} links={links} />
      ))}
      <Entry number={pr.number} current={pr.number} links={links} />
      {current && <Descendants children={current.children} current={pr.number} links={links} />}
    </nav>
  );
}

function Descendants({
  children,
  current,
  links,
}: {
  children: PrStackNode[];
  current: number;
  links?: StackLinks;
}) {
  if (children.length === 0) return null;
  if (children.length === 1) {
    const [child] = children;
    return (
      <>
        <Entry number={child.number} current={current} links={links} />
        <Descendants children={child.children} current={current} links={links} />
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
            <Entry number={child.number} current={current} links={links} bare />
            <Descendants children={child.children} current={current} links={links} />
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
  bare = false,
}: {
  number: number;
  current: number;
  links?: StackLinks;
  /** No leading arrow (inside a branching group). */
  bare?: boolean;
}) {
  const [following, setFollowing] = useState(false);
  const isCurrent = number === current;
  const isFollowed = links?.followedNumbers.has(number) ?? false;

  const follow = async () => {
    if (!links || following) return;
    setFollowing(true);
    try {
      await links.onFollow(number);
    } finally {
      setFollowing(false);
    }
  };

  return (
    <>
      {!bare && <Arrow />}
      {isCurrent ? (
        <span aria-current="page" className="rounded bg-accent/15 px-1 font-semibold text-accent">
          #{number}
        </span>
      ) : isFollowed && links ? (
        <button
          type="button"
          onClick={() => links.onOpen(number)}
          title={`Open #${number}`}
          className={clsx("rounded px-1 text-fg underline-offset-2 hover:underline", focusRing)}
        >
          #{number}
        </button>
      ) : (
        <span className="inline-flex items-center gap-1 text-muted">
          #{number}
          {links && (
            <Button
              className="h-5 px-1.5 text-2xs"
              onClick={() => void follow()}
              disabled={following}
              title={`Follow #${number}`}
            >
              Follow
            </Button>
          )}
        </span>
      )}
    </>
  );
}
