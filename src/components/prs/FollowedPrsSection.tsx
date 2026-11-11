import clsx from "clsx";
import { useEffect, useMemo, useState } from "react";
import {
  core,
  type FollowedPr,
  type PrStackNode,
  type PullRequestRow,
  type Repository,
  type RepositoryId,
} from "../../lib/core";
import { PullRequestIcon } from "../icons";
import { NewRepliesBadge, newRepliesText } from "../threads/NewReplies";
import { UnpublishedDraftsMark } from "../triage/TriageButtons";
import { focusRing } from "../ui";
import { FollowEye } from "./followStack";
import { absoluteTime, revisionName } from "./format";

export interface PrKey {
  repositoryId: RepositoryId;
  number: number;
}

export function samePr(a: PrKey | null, b: PrKey | null): boolean {
  return (
    !!a && !!b && a.repositoryId === b.repositoryId && a.number === b.number
  );
}

/** What the cached list of open PRs says about a repository's stacks (offline; no network). */
interface CachedStacks {
  /** PR number to the PR below it (null for a root). */
  parent: Map<number, number | null>;
  rows: Map<number, PullRequestRow>;
  /** The base branch of each root. */
  rootBase: Map<number, string>;
}

/** Reads the cached lists of the given repositories; reloads when `version` changes. */
function useCachedStacks(
  repositoryIds: RepositoryId[],
  version: string,
): Map<RepositoryId, CachedStacks> {
  const [cached, setCached] = useState<Map<RepositoryId, CachedStacks>>(
    () => new Map(),
  );
  const key = repositoryIds.join(",");
  useEffect(() => {
    let cancelled = false;
    (async () => {
      const result = new Map<RepositoryId, CachedStacks>();
      for (const repositoryId of key ? key.split(",").map(Number) : []) {
        const entry: CachedStacks = {
          parent: new Map(),
          rows: new Map(),
          rootBase: new Map(),
        };
        try {
          const list = await core.pullRequestList(repositoryId, "allOpen");
          for (const row of list.pullRequests) entry.rows.set(row.number, row);
          for (const stack of list.stacks) {
            entry.rootBase.set(stack.root.number, stack.baseRefName);
            const visit = (node: PrStackNode, parent: number | null) => {
              entry.parent.set(node.number, parent);
              node.children.forEach((child) => visit(child, node.number));
            };
            visit(stack.root, null);
          }
        } catch {
          // No cached list yet.
        }
        result.set(repositoryId, entry);
      }
      if (!cancelled) setCached(result);
    })();
    return () => {
      cancelled = true;
    };
  }, [key, version]);
  return cached;
}

interface TreeItem {
  number: number;
  depth: number;
  /** The followed PR, or null for an unfollowed link of the chain (from the cached list). */
  pr: FollowedPr | null;
  row: PullRequestRow | null;
  /** Shown above roots: the branch the stack is based on. */
  base: string | null;
  /** Per ancestor level, whether more siblings follow (for the connector lines). */
  lines: boolean[];
}

/**
 * Arranges a repository's followed PRs as stack trees. A PR nests under the followed PR whose
 * head branch is its base branch; otherwise under its parent in the cached stacks, where an
 * unfollowed PR in between appears as a dimmed link. Roots first, then each PR's children in
 * number order.
 */
function buildTree(
  prs: FollowedPr[],
  cache: CachedStacks | undefined,
): TreeItem[] {
  const byNumber = new Map(prs.map((pr) => [pr.number, pr]));
  const byHead = new Map<string, FollowedPr>();
  for (const pr of prs)
    if (!pr.isCrossRepository) byHead.set(pr.headRefName, pr);

  const parentOf = (number: number): number | null => {
    const pr = byNumber.get(number);
    if (pr) {
      const below = byHead.get(pr.baseRefName);
      if (below && below.number !== number) return below.number;
    }
    return cache?.parent.get(number) ?? null;
  };

  const children = new Map<number | null, number[]>();
  const placed = new Set<number>();
  for (const pr of prs) {
    // Walk up the chain, adding unfollowed links on the way; stops on a cycle.
    let number: number | null = pr.number;
    while (number !== null && !placed.has(number)) {
      placed.add(number);
      const parent = parentOf(number);
      const siblings = children.get(parent) ?? [];
      siblings.push(number);
      children.set(parent, siblings);
      number = parent;
    }
  }
  for (const list of children.values()) list.sort((a, b) => a - b);

  const items: TreeItem[] = [];
  const walk = (
    number: number,
    depth: number,
    lines: boolean[],
    path: Set<number>,
  ) => {
    if (path.has(number)) return;
    const pr = byNumber.get(number) ?? null;
    const row = cache?.rows.get(number) ?? null;
    items.push({
      number,
      depth,
      pr,
      row,
      base:
        depth === 0
          ? (pr?.baseRefName ??
            cache?.rootBase.get(number) ??
            row?.baseRefName ??
            null)
          : null,
      lines,
    });
    const kids = children.get(number) ?? [];
    const next = new Set(path).add(number);
    kids.forEach((kid, index) =>
      walk(kid, depth + 1, [...lines, index < kids.length - 1], next),
    );
  };
  (children.get(null) ?? []).forEach((root) => walk(root, 0, [], new Set()));
  return items;
}

/** The sidebar's "Followed PRs": grouped under their repository, as stack trees. */
export function FollowedPrsSection({
  followed,
  repositories,
  selected,
  onSelect,
  onFollow,
}: {
  followed: FollowedPr[] | null;
  repositories: Repository[] | null;
  selected: PrKey | null;
  onSelect: (pr: PrKey) => void;
  /** Follows an unfollowed link of a chain. */
  onFollow?: (pr: PrKey) => Promise<void>;
}) {
  const groups = useMemo(() => {
    // The core lists them by repository already; keep that order.
    const result: { repositoryId: RepositoryId; prs: FollowedPr[] }[] = [];
    for (const pr of followed ?? []) {
      const group = result[result.length - 1];
      if (group?.repositoryId === pr.repositoryId) group.prs.push(pr);
      else result.push({ repositoryId: pr.repositoryId, prs: [pr] });
    }
    return result;
  }, [followed]);
  const cached = useCachedStacks(
    groups.map((g) => g.repositoryId),
    (followed ?? [])
      .map((pr) => `${pr.repositoryId}#${pr.number}:${pr.baseRefName}`)
      .join(","),
  );

  if (followed === null) return <Hint>Loading…</Hint>;
  if (followed.length === 0) {
    return (
      <Hint>
        Follow a PR from a repository's list to keep it here, ready offline.
      </Hint>
    );
  }

  return (
    <div className="space-y-2">
      {groups.map(({ repositoryId, prs }) => {
        const repository = repositories?.find((r) => r.id === repositoryId);
        const items = buildTree(prs, cached.get(repositoryId));
        return (
          <div key={repositoryId}>
            <p className="truncate px-2 text-xs text-subtle">
              {repository?.fullName ?? "Repository"}
            </p>
            <ul className="mt-px space-y-px">
              {items.map((item) => (
                <li key={item.number}>
                  {/* The default branch says nothing; only an unusual base (a release branch, or
                      the branch of a PR that's gone) is worth a line. */}
                  {item.base && item.base !== repository?.defaultBranch && (
                    <p className="truncate px-2 pt-1 font-mono text-2xs text-subtle">
                      {item.base}
                    </p>
                  )}
                  <div className="flex">
                    <Connectors lines={item.lines} />
                    {item.pr ? (
                      <FollowedRow
                        pr={item.pr}
                        current={samePr(selected, item.pr)}
                        onSelect={() =>
                          onSelect({ repositoryId, number: item.number })
                        }
                      />
                    ) : (
                      <MissingLink
                        item={item}
                        onFollow={
                          onFollow &&
                          (() =>
                            onFollow({ repositoryId, number: item.number }))
                        }
                      />
                    )}
                  </div>
                </li>
              ))}
            </ul>
          </div>
        );
      })}
    </div>
  );
}

/** Subtle tree lines: a rule per ancestor level with more siblings below, an elbow at the last. */
function Connectors({ lines }: { lines: boolean[] }) {
  if (lines.length === 0) return null;
  return (
    <span aria-hidden="true" className="flex shrink-0 self-stretch pl-2.5">
      {lines.map((more, index) => {
        const last = index === lines.length - 1;
        return (
          <span
            key={index}
            className={clsx(
              "relative w-3",
              !last && more && "border-l border-separator",
            )}
          >
            {last && (
              <>
                <span
                  className={clsx(
                    "absolute left-0 top-0 w-px bg-separator",
                    more ? "h-full" : "h-1/2",
                  )}
                />
                <span className="absolute left-0 top-1/2 h-px w-2.5 bg-separator" />
              </>
            )}
          </span>
        );
      })}
    </span>
  );
}

function FollowedRow({
  pr,
  current,
  onSelect,
}: {
  pr: FollowedPr;
  current: boolean;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onSelect}
      aria-current={current ? "true" : undefined}
      title={describe(pr)}
      className={clsx(
        "flex min-w-0 flex-1 items-center gap-1.5 rounded-md px-2 py-1 text-left",
        current ? "bg-accent/15" : "hover:bg-fg/[0.05]",
        focusRing,
      )}
    >
      <PullRequestIcon
        width={14}
        height={14}
        className={clsx("shrink-0", prIconTone(pr))}
      />
      <span className="shrink-0 text-muted">#{pr.number}</span>
      <span className={clsx("truncate", pr.state !== "open" && "text-muted")}>
        {pr.title}
      </span>
      <PrMarks pr={pr} />
    </button>
  );
}

/** An unfollowed PR between followed ones: dimmed, with the crossed eye to follow it. */
function MissingLink({
  item,
  onFollow,
}: {
  item: TreeItem;
  onFollow?: () => Promise<void>;
}) {
  const [following, setFollowing] = useState(false);
  const follow = async () => {
    if (!onFollow) return;
    setFollowing(true);
    try {
      await onFollow();
    } finally {
      setFollowing(false);
    }
  };
  return (
    <div
      className="flex min-w-0 flex-1 items-center gap-1.5 px-2 py-1"
      title="Not followed: the stack passes through this PR"
    >
      <PullRequestIcon
        width={14}
        height={14}
        className="shrink-0 text-subtle opacity-60"
      />
      <span className="shrink-0 text-muted opacity-60">#{item.number}</span>
      <span className="truncate text-muted opacity-60">
        {item.row?.title ?? ""}
      </span>
      {onFollow && (
        <FollowEye
          number={item.number}
          followed={false}
          size={14}
          progress={following ? "Following…" : null}
          disabled={following}
          onFollow={() => void follow()}
          className="ml-auto"
        />
      )}
    </div>
  );
}

/** The PR icon's colour: open, draft, merged or closed. */
function prIconTone(pr: FollowedPr): string {
  if (pr.state === "merged") return "text-accent";
  if (pr.state === "closed") return "text-danger";
  return pr.isDraft ? "text-subtle" : "text-success";
}

/** Compact marks at the end of a followed PR's row: new replies, a newer revision, merged or
 * closed. */
function PrMarks({ pr }: { pr: FollowedPr }) {
  if (
    !pr.hasNewRevision &&
    pr.state === "open" &&
    pr.newReplies <= 0 &&
    pr.draftsNeedingTriage <= 0
  ) {
    return null;
  }
  return (
    <span className="ml-auto flex shrink-0 items-center gap-1 pl-1">
      <NewRepliesBadge pr={pr} compact />
      {pr.draftsNeedingTriage > 0 && pr.state === "open" && (
        <span
          title={`${pr.draftsNeedingTriage} ${pr.draftsNeedingTriage === 1 ? "draft needs" : "drafts need"} triage`}
          className="rounded bg-warning/15 px-1 text-2xs font-medium tabular-nums text-warning"
        >
          triage {pr.draftsNeedingTriage}
        </span>
      )}
      <UnpublishedDraftsMark pr={pr} />
      {pr.hasNewRevision && !pr.refsDeletedAt && (
        <span className="rounded bg-warning/15 px-1 font-mono text-2xs font-medium text-warning">
          {revisionName(pr.latest, pr.pinnedRevision)}
        </span>
      )}
      {pr.state !== "open" && (
        <span className="rounded bg-fg/[0.06] px-1 text-2xs font-medium text-muted">
          {pr.state === "merged" ? "Merged" : "Closed"}
        </span>
      )}
    </span>
  );
}

function describe(pr: FollowedPr): string {
  const lines = [`#${pr.number} ${pr.title}`];
  if (pr.newReplies > 0) lines.push(`${newRepliesText(pr.newReplies)} since you last opened it`);
  if (pr.hasNewRevision && !pr.refsDeletedAt) {
    lines.push(
      `Revision ${revisionName(pr.latest, pr.pinnedRevision)} is available (reviewing revision ${revisionName(pr.pinnedRevision, pr.latest)})`,
    );
  }
  if (pr.draftsNeedingTriage > 0) {
    lines.push(
      `${pr.draftsNeedingTriage} ${pr.draftsNeedingTriage === 1 ? "draft needs" : "drafts need"} triage after moving to another revision`,
    );
  }
  if (pr.state !== "open")
    lines.push(pr.state === "merged" ? "Merged" : "Closed");
  if (pr.unpublishedDraftsWarning) {
    lines.push(
      `You still have ${pr.drafts} unpublished ${pr.drafts === 1 ? "draft" : "drafts"} on it`,
    );
  }
  if (pr.refsDeletedAt) lines.push("Its commits were removed from your clone");
  lines.push(`Last synced ${absoluteTime(pr.lastSyncedAt)}`);
  return lines.join("\n");
}

function Hint({ children }: { children: string }) {
  return <p className="px-2 py-1 text-sm text-subtle">{children}</p>;
}
