import { useEffect, useState } from "react";
import {
  core,
  errorMessage,
  type FollowedPr,
  type MoveReport,
  type NewerRevision,
} from "../../lib/core";
import { CloseIcon } from "../icons";
import { attentionText, carriedText } from "../triage/format";
import { openDraftTriage } from "../triage/store";
import { Button, IconButton } from "../ui";
import { absoluteTime, relativeTime, revisionName, useNow } from "./format";
import { RefreshIcon } from "./icons";

/** How long a merged or closed PR keeps its commits in the clone (`REFS_KEPT_DAYS` in the core). */
const REFS_KEPT_DAYS = 14;
const DAY = 24 * 60 * 60 * 1000;

/**
 * The sync banners of a followed PR, stacked full-width: a newer revision (or, once moved, what
 * the move did), then merged or closed. Each renders nothing when it doesn't apply. Meant for
 * FollowedPrView's banner area. `onMoved` runs after the review moved to a newer revision, with
 * the PR as it is now (pinned to that revision): the host reloads its followed PRs.
 */
export function PrSyncBanners({
  pr,
  onMoved,
}: {
  pr: FollowedPr;
  onMoved?: (report: MoveReport) => void;
}) {
  const [moved, setMoved] = useState<MoveReport | null>(null);
  return (
    <>
      <NewRevisionBanner
        pr={pr}
        moved={moved}
        onMoved={(report) => {
          setMoved(report);
          onMoved?.(report);
        }}
      />
      {moved && <MovedNotice report={moved} onDismiss={() => setMoved(null)} />}
      <ClosedPrNotice pr={pr} />
    </>
  );
}

/**
 * "Revision a1b2c3d is available: X files, Y change blocks differ", with "Move to a1b2c3d". The
 * pinned revision never changes on its own: moving is the reviewer's decision, and re-checks
 * applied state (blocks that are unchanged stay applied, reworked ones reopen). Revisions are
 * named by their head commit, never by number.
 */
export function NewRevisionBanner({
  pr,
  moved = null,
  onMoved,
}: {
  pr: FollowedPr;
  /** The last move made from this banner: hides it until the PR catches up. */
  moved?: MoveReport | null;
  onMoved?: (report: MoveReport) => void;
}) {
  const [delta, setDelta] = useState<NewerRevision | null>(null);
  const [failed, setFailed] = useState(false);
  const [moving, setMoving] = useState(false);
  const [moveError, setMoveError] = useState<string | null>(null);
  const pinned = pr.pinnedRevision.number;
  const latest = pr.latestRevision;
  // Until the PR handed in catches up with a move made here, the move already answered.
  const alreadyMoved = moved !== null && moved.to.number >= latest;
  const shown = pr.hasNewRevision && !pr.refsDeletedAt && !alreadyMoved;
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

  useEffect(() => setMoveError(null), [pinned, latest]);

  const move = () => {
    setMoving(true);
    setMoveError(null);
    core.moveToRevision(pr.repositoryId, pr.number, latest).then(
      (report) => {
        setMoving(false);
        onMoved?.(report);
      },
      (error) => {
        setMoving(false);
        setMoveError(errorMessage(error));
      },
    );
  };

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
      <p className="min-w-0 flex-1 truncate" title={moveError ?? removed}>
        <span className="font-medium">
          Revision <span className="font-mono">{latestName}</span> is available
        </span>
        {counts}
        {moveError ? (
          <span className="text-danger"> · Couldn't move: {moveError}</span>
        ) : (
          <span className="text-muted">
            {" "}
            · you're reviewing <span className="font-mono">{pinnedName}</span>
          </span>
        )}
      </p>
      <Button
        disabled={moving}
        onClick={move}
        title={`Review revision ${latestName} instead: unchanged changes stay applied, reworked ones reopen, and drafts are carried over (any that can't be wait for triage)`}
      >
        {moving ? (
          "Moving…"
        ) : (
          <>
            Move to <span className="font-mono">{latestName}</span>
          </>
        )}
      </Button>
    </div>
  );
}

/** "Moved to a1b2c3d: 42 blocks still applied, 3 reopened, 5 new", until dismissed. */
export function MovedNotice({ report, onDismiss }: { report: MoveReport; onDismiss: () => void }) {
  const name = revisionName(report.to, report.from);
  const parts = [
    `${plural(report.carried, "block")} still applied`,
    `${report.reopened} reopened`,
    `${report.new} new`,
  ];
  // Drafts were re-anchored too (ticket 16): "5 drafts carried over automatically · 3 drafts
  // need your attention", with Triage.
  const carried = carriedText(report.drafts.carried);
  const attention = attentionText(report.drafts.needsTriage);
  return (
    <div
      role="status"
      className="flex items-center gap-2 border-b border-separator bg-accent/[0.06] px-4 py-1.5 text-sm"
    >
      <RefreshIcon width={14} height={14} className="shrink-0 text-accent" />
      <div className="min-w-0 flex-1">
        <p
          className="truncate"
          title={
            report.reopened > 0
              ? "Reopened changes were viewed before and reworked since: they show how you viewed them (red) against how they are now (green). Hold ⌥ for the diff against the base."
              : undefined
          }
        >
          <span className="font-medium">
            Moved to <span className="font-mono">{name}</span>
          </span>
          : {parts.join(", ")}
          <span className="text-muted">
            {" "}
            (from <span className="font-mono">{revisionName(report.from, report.to)}</span>)
          </span>
        </p>
        {(carried || attention) && (
          <p className="truncate text-muted">
            {carried}
            {carried && attention && " · "}
            {attention && <span className="font-medium text-warning">{attention}</span>}
          </p>
        )}
      </div>
      {report.drafts.needsTriage > 0 && (
        <Button
          onClick={() => openDraftTriage(report.pullRequest)}
          title="Go through the drafts that couldn't be carried over, one at a time"
        >
          Triage
        </Button>
      )}
      <IconButton label="Dismiss" onClick={onDismiss}>
        <CloseIcon width={12} height={12} />
      </IconButton>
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
      {pr.unpublishedDraftsWarning && (
        <span className="font-medium text-warning">
          You still have {plural(pr.drafts, "unpublished draft")} on it: publish{" "}
          {pr.drafts === 1 ? "it" : "them"}, or {pr.drafts === 1 ? "it stays" : "they stay"} on
          this Mac only.{" "}
        </span>
      )}
      {commits}
    </div>
  );
}

function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? "" : "s"}`;
}
