/**
 * The PR list's hover card (story 205): where a PR stands, at a glance, after the pointer rests on
 * a row's title for a moment. Its reviewers and their verdicts, the author, the assignees, how far
 * your review is (followed PRs), CI, conflicts, size, branches and activity. Everything but your
 * review's progress comes with the list (R3, R11) or from the followed PR; the progress is read
 * from this Mac when the card opens. It never takes the pointer: moving on closes it.
 */
import clsx from "clsx";
import { PeopleIcon } from "@primer/octicons-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import {
  core,
  type CiSummary,
  type FollowedPr,
  type PullRequestRow,
  type RepositoryId,
  type ReviewProgress,
} from "../../lib/core";
import { Avatar } from "../avatar/Avatar";
import { ProgressRing } from "../diff/toolbarControls";
import { AnchoredPopover } from "../popover";
import { Badge } from "../ui";
import { branches, relativeTime } from "./format";
import { CheckIcon, CrossIcon, DotIcon } from "./icons";
import { REVIEW_LABEL, ReviewMark } from "./ReviewMark";

/** How long the pointer rests on a row before its card opens. */
const OPEN_DELAY = 500;

/**
 * Opens a hover card on `open(element)` after a moment, closes it at once on `close()`, and when
 * the page scrolls (the card would stay behind) or the window loses focus.
 */
export function useHoverCard(): {
  anchor: HTMLElement | null;
  open: (element: HTMLElement) => void;
  close: () => void;
} {
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const timer = useRef<number | null>(null);
  const cancel = useCallback(() => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = null;
  }, []);
  const close = useCallback(() => {
    cancel();
    setAnchor(null);
  }, [cancel]);
  const open = useCallback(
    (element: HTMLElement) => {
      cancel();
      timer.current = window.setTimeout(() => {
        timer.current = null;
        setAnchor(element);
      }, OPEN_DELAY);
    },
    [cancel],
  );
  useEffect(() => cancel, [cancel]);
  useEffect(() => {
    if (!anchor) return;
    window.addEventListener("scroll", close, true);
    window.addEventListener("blur", close);
    return () => {
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("blur", close);
    };
  }, [anchor, close]);
  return { anchor, open, close };
}

export function PrHoverCard({
  anchor,
  pr,
  followedPr,
  repositoryId,
  now,
  hint,
}: {
  anchor: HTMLElement;
  pr: PullRequestRow;
  /** What's stored about it when followed. */
  followedPr: FollowedPr | null;
  repositoryId: RepositoryId;
  now: number;
  /** What a click does, at the bottom. */
  hint: string | null;
}) {
  const open = !followedPr || followedPr.state === "open";
  // The sync's for a followed PR (the freshest), else the list's; none once merged or closed.
  const status = open ? (followedPr?.reviewStatus ?? pr.reviewStatus) : null;
  const { base, head } = branches(pr);
  const labels = followedPr?.labels ?? [];
  return (
    <AnchoredPopover
      anchor={anchor}
      label={`#${pr.number} at a glance`}
      className="w-[23rem] max-w-[calc(100vw-16px)] px-3 py-2.5 text-xs"
    >
      <p className="line-clamp-2 text-sm font-medium leading-snug text-fg">
        {pr.title} <span className="font-normal text-muted">#{pr.number}</span>
      </p>
      {(pr.isDraft || !open || labels.length > 0) && (
        <div className="mt-1.5 flex flex-wrap items-center gap-1">
          {pr.isDraft && <Badge>Draft</Badge>}
          {followedPr && !open && (
            <Badge tone={followedPr.state === "merged" ? "done" : "neutral"}>
              {followedPr.state === "merged" ? "Merged" : "Closed"}
            </Badge>
          )}
          {labels.map((label) => (
            <span
              key={label.name}
              className="inline-flex items-center gap-1 rounded-full border border-separator px-1.5 py-px"
            >
              <span
                aria-hidden="true"
                className="h-2 w-2 rounded-full"
                style={{ backgroundColor: `#${label.color}` }}
              />
              {label.name}
            </span>
          ))}
        </div>
      )}

      <dl className="mt-2.5 grid grid-cols-[5.75rem_minmax(0,1fr)] items-start gap-x-2 gap-y-2">
        <Field label="Review">
          <ReviewField pr={pr} status={status} />
        </Field>
        <Field label="Author">
          {pr.author ? (
            <PersonLine
              login={pr.author.login}
              name={pr.author.name ?? null}
              avatarUrl={pr.authorAvatarUrl}
            />
          ) : (
            <span className="text-muted">A deleted account</span>
          )}
        </Field>
        <Field label={pr.assignees.length > 1 ? "Assignees" : "Assignee"}>
          {pr.assignees.length === 0 ? (
            <span className="text-muted">Nobody</span>
          ) : (
            <div className="space-y-1">
              {pr.assignees.map((assignee) => (
                <PersonLine
                  key={assignee.login}
                  login={assignee.login}
                  name={assignee.name ?? null}
                  avatarUrl={assignee.avatarUrl}
                />
              ))}
            </div>
          )}
        </Field>
        <Field label="Your review">
          <YourReview repositoryId={repositoryId} followedPr={followedPr} />
        </Field>
        <Field label="CI">
          <CiField ci={pr.ci} />
        </Field>
        {open && (
          <Field label="Conflicts">
            {pr.hasConflicts === null ? (
              <span className="text-muted">Not known yet</span>
            ) : pr.hasConflicts ? (
              <Line icon={<CrossIcon width={12} height={12} className="text-danger" />}>
                <span className="text-danger">Conflicts with {base}</span>
              </Line>
            ) : (
              <Line icon={<CheckIcon width={12} height={12} className="text-success" />}>
                None with {base}
              </Line>
            )}
          </Field>
        )}
        {pr.size && (
          <Field label="Size">
            <span className="font-mono tabular-nums">
              <span className="text-success">+{pr.size.additions}</span>{" "}
              <span className="text-danger">−{pr.size.deletions}</span>
            </span>{" "}
            in {pr.size.changedFiles} {pr.size.changedFiles === 1 ? "file" : "files"}
          </Field>
        )}
        <Field label="Branches">
          <span className="break-all font-mono">
            {base} ← {head}
          </span>
        </Field>
        <Field label="Activity">
          Opened {relativeTime(pr.createdAt, now)}, updated {relativeTime(pr.updatedAt, now)}
        </Field>
      </dl>
      {hint && <p className="mt-2.5 border-t border-separator pt-2 text-subtle">{hint}</p>}
    </AnchoredPopover>
  );
}

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <>
      <dt className="pt-px text-subtle">{label}</dt>
      <dd className="min-w-0 text-fg">{children}</dd>
    </>
  );
}

/** An icon (or avatar) in front of a line of text, aligned to its first line. */
function Line({ icon, children }: { icon: ReactNode; children: ReactNode }) {
  return (
    <div className="flex min-w-0 items-center gap-1.5">
      <span className="flex w-4 shrink-0 justify-center">{icon}</span>
      <span className="min-w-0 truncate">{children}</span>
    </div>
  );
}

/** Avatar, full name and login ("Ada Lovelace ada"), or the login alone without a name. */
function PersonLine({
  login,
  name,
  avatarUrl,
  after,
}: {
  login: string;
  name: string | null;
  avatarUrl: string | null;
  after?: ReactNode;
}) {
  return (
    <Line icon={<Avatar login={login} avatarUrl={avatarUrl} size={16} title="" />}>
      {name ? (
        <>
          {name} <span className="text-muted">{login}</span>
        </>
      ) : (
        login
      )}
      {after}
    </Line>
  );
}

/** Where it stands, then each reviewer's verdict, then whose review is still requested. */
function ReviewField({
  pr,
  status,
}: {
  pr: PullRequestRow;
  status: PullRequestRow["reviewStatus"];
}) {
  // A request that's still pending outranks an older verdict of the same person.
  const requested = new Set(pr.requestedReviewers.map((login) => login.toLowerCase()));
  const verdicts = pr.latestReviews.filter((review) => !requested.has(review.login.toLowerCase()));
  return (
    <div className="space-y-1">
      {status ? (
        <Line icon={<ReviewMark status={status} size={12} />}>
          <span className="font-medium">{REVIEW_LABEL[status]}</span>
          {status === "approved" && pr.reviewRequired && (
            <span
              className="text-muted"
              title="Its branch protection wants more before merging: another approval, a code owner's, or an approval after the latest push"
            >
              {" "}
              · GitHub still requires a review
            </span>
          )}
        </Line>
      ) : (
        <span className="text-muted">Not known</span>
      )}
      {verdicts.map((review) => (
        <PersonLine
          key={review.login}
          login={review.login}
          name={review.name}
          avatarUrl={review.avatarUrl}
          after={
            review.approved ? (
              <span className="text-success"> approved</span>
            ) : (
              <span className="text-danger"> requested changes</span>
            )
          }
        />
      ))}
      {pr.requestedReviewers.map((reviewer) =>
        reviewer.includes("/") ? (
          <Line key={reviewer} icon={<PeopleIcon size={12} className="text-muted" />}>
            {reviewer}
            <span className="text-warning"> requested</span>
          </Line>
        ) : (
          <PersonLine
            key={reviewer}
            login={reviewer}
            name={null}
            avatarUrl={null}
            after={<span className="text-warning"> requested</span>}
          />
        ),
      )}
    </div>
  );
}

/** How far your review is: the pinned revision's viewed hunks, read when the card opens. */
function YourReview({
  repositoryId,
  followedPr,
}: {
  repositoryId: RepositoryId;
  followedPr: FollowedPr | null;
}) {
  const number = followedPr?.number ?? null;
  const readable = !!followedPr && !followedPr.refsDeletedAt;
  const [progress, setProgress] = useState<ReviewProgress | "failed" | null>(null);
  useEffect(() => {
    if (number === null || !readable) return;
    let current = true;
    core.reviewProgress(repositoryId, number).then(
      (loaded) => current && setProgress(loaded),
      () => current && setProgress("failed"),
    );
    return () => {
      current = false;
    };
  }, [repositoryId, number, readable]);

  if (!followedPr) return <span className="text-muted">Not followed</span>;
  const extras = [
    followedPr.hasNewRevision && !followedPr.refsDeletedAt ? (
      <span key="revision" className="text-warning">
        A new revision is waiting
      </span>
    ) : null,
    followedPr.newReplies > 0 ? (
      <span key="replies" className="text-accent">
        {followedPr.newReplies} new {followedPr.newReplies === 1 ? "reply" : "replies"}
      </span>
    ) : null,
    followedPr.drafts > 0 ? (
      <span key="drafts">
        {followedPr.drafts} unpublished {followedPr.drafts === 1 ? "draft" : "drafts"}
      </span>
    ) : null,
  ].filter(Boolean);
  return (
    <div className="space-y-1">
      {!readable ? (
        <span className="text-muted">Its commits were cleaned up</span>
      ) : progress === null ? (
        <span className="text-muted">…</span>
      ) : progress === "failed" ? (
        <span className="text-muted">Couldn't be read</span>
      ) : (
        <ProgressLine progress={progress} />
      )}
      {extras.length > 0 && <div className="flex flex-wrap gap-x-2">{extras}</div>}
    </div>
  );
}

function ProgressLine({ progress }: { progress: ReviewProgress }) {
  const { appliedHunks: applied, totalHunks: total } = progress;
  const done = total > 0 && applied === total;
  const filesLeft = progress.totalFiles - progress.appliedFiles;
  return (
    <Line icon={<ProgressRing fraction={total ? applied / total : 0} done={done} />}>
      {/* Rounded down, as in the PR: 100% only once every hunk is viewed. */}
      <span className={clsx("font-medium tabular-nums", done ? "text-success" : "text-accent")}>
        {total ? Math.floor((applied / total) * 100) : 0}%
      </span>{" "}
      <span className="tabular-nums text-muted">
        {applied}/{total} hunks
        {filesLeft > 0 && `, ${filesLeft} ${filesLeft === 1 ? "file" : "files"} left`}
      </span>
    </Line>
  );
}

function CiField({ ci }: { ci: CiSummary | null }) {
  if (!ci) return <span className="text-muted">No checks</span>;
  const parts = [
    ci.failed && `${ci.failed} failed`,
    ci.pending && `${ci.pending} running`,
    ci.succeeded && `${ci.succeeded} passed`,
    ci.neutral && `${ci.neutral} skipped`,
  ].filter(Boolean);
  const [Icon, tone] =
    ci.state === "success"
      ? [CheckIcon, "text-success"]
      : ci.state === "failure" || ci.state === "error"
        ? [CrossIcon, "text-danger"]
        : [DotIcon, "text-warning"];
  return (
    <Line icon={<Icon width={12} height={12} className={tone} />}>
      {parts.length > 0 ? parts.join(", ") : "No checks reported yet"}
    </Line>
  );
}
