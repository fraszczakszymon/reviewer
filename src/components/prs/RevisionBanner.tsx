import { useEffect, useState } from "react";
import { core, type FollowedPr, type NewerRevision } from "../../lib/core";
import { Button } from "../ui";
import { absoluteTime, relativeTime, revisionName, useNow } from "./format";
import { RefreshIcon } from "./icons";

/** How long a merged or closed PR keeps its commits in the clone (`REFS_KEPT_DAYS` in the core). */
const REFS_KEPT_DAYS = 14;
const DAY = 24 * 60 * 60 * 1000;

/**
 * The sync banners of a followed PR, stacked full-width: a newer revision, then merged or
 * closed. Each renders nothing when it doesn't apply. Meant for FollowedPrView's banner area.
 */
export function PrSyncBanners({ pr }: { pr: FollowedPr }) {
  return (
    <>
      <NewRevisionBanner pr={pr} />
      <ClosedPrNotice pr={pr} />
    </>
  );
}

/**
 * "Revision a1b2c3d is available: X files, Y change blocks differ". The pinned revision never
 * changes on its own; moving to the newer one is ticket 11. Revisions are named by their head
 * commit, never by number.
 */
export function NewRevisionBanner({ pr }: { pr: FollowedPr }) {
  const [delta, setDelta] = useState<NewerRevision | null>(null);
  const [failed, setFailed] = useState(false);
  const pinned = pr.pinnedRevision.number;
  const latest = pr.latestRevision;
  const shown = pr.hasNewRevision && !pr.refsDeletedAt;
  const latestName = revisionName(pr.latest, pr.pinnedRevision);
  const pinnedName = revisionName(pr.pinnedRevision, pr.latest);

  useEffect(() => {
    setDelta(null);
    setFailed(false);
    if (!shown) return;
    let current = true;
    core.newerRevision(pr.repositoryId, pr.number).then(
      (value) => {
        if (current) setDelta(value);
      },
      () => {
        if (current) setFailed(true);
      },
    );
    return () => {
      current = false;
    };
  }, [shown, pr.repositoryId, pr.number, pinned, latest]);

  if (!shown) return null;
  const counts =
    delta && delta.latest === latest
      ? `: ${plural(delta.changedFiles, "file")}, ${plural(delta.changedBlocks, "change block")} differ`
      : failed
        ? ""
        : "…";
  const removed =
    delta && delta.removedBlocks > 0
      ? `${plural(delta.removedBlocks, "change block")} of revision ${pinnedName} ${delta.removedBlocks === 1 ? "is" : "are"} gone in revision ${latestName}.`
      : undefined;

  return (
    <div
      role="status"
      className="flex items-center gap-2 border-b border-warning/30 bg-warning/10 px-4 py-1.5 text-sm"
    >
      <RefreshIcon width={14} height={14} className="shrink-0 text-warning" />
      <p className="min-w-0 flex-1 truncate" title={removed}>
        <span className="font-medium">
          Revision <span className="font-mono">{latestName}</span> is available
        </span>
        {counts}
        <span className="text-muted">
          {" "}
          · you're reviewing <span className="font-mono">{pinnedName}</span>
        </span>
      </p>
      {/* A disabled button shows no tooltip, so the wrapper carries it. */}
      <span title="Coming in ticket 11" className="shrink-0">
        <Button disabled>
          Move to <span className="font-mono">{latestName}</span>
        </Button>
      </span>
    </div>
  );
}

/** Merged or closed: when, and what happens (or happened) to its commits in the clone. */
export function ClosedPrNotice({ pr }: { pr: FollowedPr }) {
  const now = useNow();
  if (pr.state === "open") return null;
  const verb = pr.state === "merged" ? "merged" : "closed";
  const when = (pr.state === "merged" ? pr.mergedAt : pr.closedAt) ?? pr.closedAt;
  const since = when ? ` ${relativeTime(when, now)}` : "";
  let commits: string;
  if (pr.refsDeletedAt) {
    commits = `Reviewer removed its commits from your clone ${relativeTime(pr.refsDeletedAt, now)}; everything it stored about the PR is kept.`;
  } else if (when && !Number.isNaN(Date.parse(when))) {
    const removal = new Date(Date.parse(when) + REFS_KEPT_DAYS * DAY);
    commits = `Its commits stay in your clone until ${removal.toLocaleDateString(undefined, { month: "short", day: "numeric" })}.`;
  } else {
    commits = `Its commits stay in your clone for ${REFS_KEPT_DAYS} days.`;
  }
  return (
    <div
      role="status"
      className="border-b border-separator bg-fg/[0.03] px-4 py-1.5 text-sm text-muted"
      title={when ? absoluteTime(when) : undefined}
    >
      <span className="font-medium text-fg">
        This PR was {verb}
        {since}.
      </span>{" "}
      {commits}
    </div>
  );
}

function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? "" : "s"}`;
}
