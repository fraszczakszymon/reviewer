/**
 * The review dialog (spec: user stories 74–79, 127; ticket 17): the summary, Comment / Approve /
 * Request changes, and every comment exactly as it will be sent (the core's preview), then
 * Publish (`⌘↵`). Approve and Request changes are hidden on your own PRs. While publishing it
 * shows "Posting 2/5 comments…"; a refusal or failure is explained in place, with "Move to
 * `f00ba12`" when the PR moved on GitHub. Offline it still opens, with Publish disabled.
 *
 * Your pending review on github.com (ticket 19) is checked for as the dialog opens: its comments
 * are imported, the dialog says "Includes your pending review from github.com" and the preview
 * that it will be replaced by this review. Its summary, if it had one, starts this one's.
 */
import clsx from "clsx";
import { isMentionListOpen, useMentions } from "../conversation/mentions";
import { AlertIcon, FileIcon, MarkGithubIcon } from "@primer/octicons-react";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import {
  core,
  errorMessage,
  onPublishProgress,
  PublishError,
  type FollowedPr,
  type MoveReport,
  type MovedTo,
  type PreviewComment,
  type PublishedReview,
  type PublishFailure,
  type PublishPreview,
  type PublishProgress,
  type ReviewEvent,
} from "../../lib/core";
import { refreshAccessStatus } from "../../lib/githubAccess";
import { Markdown } from "../conversation/Markdown";
import { AttachButton, useAttach } from "../conversation/attach";
import { notifyReactionsChanged } from "../conversation/Reactions";
import { notifyDraftsChanged, usePrDrafts } from "../drafts/store";
import { OutboxPreview, outboxSummary } from "../outbox/OutboxPreview";
import { notifyOutboxChanged, usePrOutbox } from "../outbox/store";
import { notifyThreadsChanged } from "../threads/store";
import { shortOid } from "../prs/format";
import { Button, IconButton, Kbd, RichText } from "../ui";
import { AdoptedReviewMark, adoptedDetails } from "./AdoptedReviewMark";
import { checkPendingReview } from "./adopted";
import {
  EVENT_HINT,
  EVENT_LABEL,
  plural,
  previewLocation,
  progressText,
  replacementNotice,
} from "./format";
import { syncAndWait } from "./online";

/** Summaries and events being written, per PR, kept while the dialog is closed. */
const summaries = new Map<string, string>();
const events = new Map<string, ReviewEvent>();
/** Adopted pending reviews whose summary already started this one's (ticket 19). */
const seededSummaries = new Set<string>();

const EVENTS: ReviewEvent[] = ["comment", "approve", "requestChanges"];

export function ReviewDialog({
  pr,
  offline,
  onClose,
  onPublished,
  onMoved,
  onTriage,
}: {
  pr: FollowedPr;
  /** GitHub looks unreachable: Publish is disabled. */
  offline: boolean;
  onClose: () => void;
  onPublished: (review: PublishedReview) => void;
  /** The review moved to another revision from here (drafts re-anchored, ticket 16). */
  onMoved: (report: MoveReport) => void;
  /** Drafts wait for triage: go through it, then come back here. */
  onTriage: () => void;
}) {
  const key = `${pr.repositoryId}#${pr.number}`;
  const [summary, setSummaryState] = useState(() => summaries.get(key) ?? "");
  const [event, setEventState] = useState<ReviewEvent>(() => events.get(key) ?? "comment");
  const [writing, setWriting] = useState(true);
  const [preview, setPreview] = useState<PublishPreview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [publishing, setPublishing] = useState(false);
  const [progress, setProgress] = useState<PublishProgress | null>(null);
  const [failure, setFailure] = useState<PublishFailure | null>(null);
  const { drafts } = usePrDrafts(pr.repositoryId, pr.number);
  const { items: outbox } = usePrOutbox(pr.repositoryId, pr.number);
  const area = useRef<HTMLTextAreaElement>(null);

  const setSummary = (value: string) => {
    setSummaryState(value);
    summaries.set(key, value);
  };
  const [attachError, setAttachError] = useState<string | null>(null);
  /** Changes the box's text, from what it is when the change lands (attachments, `@`). */
  const editText = (edit: (text: string) => string) =>
    setSummaryState((current) => {
      const next = edit(current);
      summaries.set(key, next);
      return next;
    });
  const attach = useAttach({
    area,
    update: editText,
    onError: setAttachError,
  });
  // `@` suggestions (story 228).
  const mentions = useMentions({ area, update: editText });
  const setEvent = (value: ReviewEvent) => {
    setEventState(value);
    events.set(key, value);
  };

  // The preview: exactly what would be sent, reloaded as the summary, the event or the drafts
  // change (typing is debounced).
  const loaded = useRef(false);
  useEffect(() => {
    let cancelled = false;
    const timer = window.setTimeout(
      () => {
        core.publishPreview(pr.repositoryId, pr.number, { body: summary, event }).then(
          (value) => {
            if (cancelled) return;
            loaded.current = true;
            setPreview(value);
            setPreviewError(null);
          },
          (error) => !cancelled && setPreviewError(errorMessage(error)),
        );
      },
      loaded.current ? 250 : 0,
    );
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [pr.repositoryId, pr.number, pr.pinnedRevision.number, summary, event, drafts, outbox]);

  // GitHub refuses Approve and Request changes on your own PR: they aren't offered.
  const own = preview?.ownPullRequest ?? false;
  useEffect(() => {
    if (own && event !== "comment") setEvent("comment");
    // `setEvent` only writes state and the per-PR memory.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [own, event]);

  // Progress of this PR's publish.
  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | null = null;
    onPublishProgress((update) => {
      if (active && update.repositoryId === pr.repositoryId && update.number === pr.number) {
        setProgress(update.progress);
      }
    }).then(
      (stop) => {
        if (active) unlisten = stop;
        else stop();
      },
      () => {},
    );
    return () => {
      active = false;
      unlisten?.();
    };
  }, [pr.repositoryId, pr.number]);

  // Grow the summary box with its text.
  useLayoutEffect(() => {
    const element = area.current;
    if (!element) return;
    element.style.height = "auto";
    const borders = element.offsetHeight - element.clientHeight;
    element.style.height = `${Math.min(element.scrollHeight + borders, 240)}px`;
  }, [summary, writing]);

  useEffect(() => {
    area.current?.focus();
  }, []);

  // Esc closes (unless publishing), before the app's Esc leaves the PR.
  useEffect(() => {
    const onKeyDown = (keyEvent: KeyboardEvent) => {
      if (keyEvent.key !== "Escape" || keyEvent.defaultPrevented || keyEvent.isComposing) return;
      // An `@` list open in the summary closes first (the textarea's own Esc).
      if (isMentionListOpen()) return;
      keyEvent.preventDefault();
      keyEvent.stopImmediatePropagation();
      if (!publishing) onClose();
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [publishing, onClose]);

  // Your pending review on github.com (ticket 19): imported now, so the preview shows it. Offline,
  // or when GitHub can't say, publishing checks again anyway.
  useEffect(() => {
    if (offline) return;
    checkPendingReview(pr.repositoryId, pr.number).catch(() => {});
    // Once per opening (and when coming back online).
  }, [pr.repositoryId, pr.number, offline]);

  // Its summary, if it had one, starts this review's (publishing replaces it).
  const adopted = preview?.adoptedReview ?? null;
  useEffect(() => {
    if (!adopted || !adopted.body.trim() || seededSummaries.has(adopted.reviewId)) return;
    seededSummaries.add(adopted.reviewId);
    if (!summary.trim()) setSummary(adopted.body);
    // `setSummary` only writes state and the per-PR memory; `summary` is read once.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [adopted]);

  const blocked = preview?.blocked ?? null;
  const canPublish =
    !!preview && !blocked && !offline && !publishing && attach.adding === 0;

  const publish = async () => {
    if (!canPublish) return;
    setPublishing(true);
    setFailure(null);
    setProgress(null);
    try {
      const review = await core.publishReview(pr.repositoryId, pr.number, {
        body: summary,
        event,
      });
      summaries.delete(key);
      events.delete(key);
      notifyDraftsChanged();
      notifyOutboxChanged();
      // Queued reactions went out: their pills stop being pending (the core cached GitHub's).
      if (review.reactions > 0) {
        notifyReactionsChanged();
        notifyThreadsChanged();
      }
      onPublished(review);
    } catch (error) {
      const failed: PublishFailure =
        error instanceof PublishError
          ? error.failure
          : {
              code: "unknown",
              message: errorMessage(error),
              movedTo: null,
              pendingReviewLeft: false,
            };
      setFailure(failed);
      setProgress(null);
      setPublishing(false);
      refreshAccessStatus(); // a refused write turns read-only mode on
      // Your pending review on github.com changed (ticket 19): what was imported shows now.
      if (failed.code === "pending_review_changed") {
        notifyDraftsChanged();
        notifyOutboxChanged();
      }
    }
  };

  const shown = failure ?? blocked;
  const comments = preview?.comments ?? [];
  const threads = comments.filter((comment) => comment.placement !== "summary").length;

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center bg-black/30 pt-[8vh]"
      onMouseDown={(mouse) => {
        if (mouse.target === mouse.currentTarget && !publishing) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="review-dialog-title"
        className="flex max-h-[84vh] w-[min(46rem,94vw)] flex-col rounded-lg border border-separator bg-raised text-sm shadow-xl"
        onKeyDown={(keyEvent) => {
          // Keys typed here never reach the diff's shortcuts behind the dialog.
          keyEvent.stopPropagation();
          if (keyEvent.key === "Enter" && keyEvent.metaKey && !keyEvent.shiftKey) {
            keyEvent.preventDefault();
            void publish();
          }
        }}
      >
        <header className="flex shrink-0 items-center gap-2 border-b border-separator px-4 py-2.5">
          <h2 id="review-dialog-title" className="min-w-0 truncate text-base font-semibold">
            Review <span className="font-normal text-muted">#{pr.number}</span>{" "}
            <span className="font-normal">{pr.title}</span>
          </h2>
          {adopted && <AdoptedReviewMark adopted={adopted} className="h-6" />}
          <span
            className="ml-auto shrink-0 font-mono text-xs text-muted"
            title={`The review is started at the pinned head, ${pr.pinnedRevision.headOid}`}
          >
            at {shortOid(pr.pinnedRevision.headOid)}
          </span>
          <IconButton label="Close (Esc)" onClick={onClose} disabled={publishing}>
            <svg width={12} height={12} viewBox="0 0 12 12" aria-hidden="true">
              <path d="M2.5 2.5l7 7M9.5 2.5l-7 7" stroke="currentColor" strokeWidth={1.4} />
            </svg>
          </IconButton>
        </header>

        <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-3">
          <section aria-label="Summary">
            <div className="mb-1 flex items-center gap-2">
              <h3 className="text-xs font-semibold uppercase tracking-wide text-muted">Summary</h3>
              <span className="ml-auto flex items-center gap-0.5">
                {!publishing && <AttachButton attach={attach} />}
                <Tab selected={writing} onClick={() => setWriting(true)}>
                  Write
                </Tab>
                <Tab selected={!writing} onClick={() => setWriting(false)}>
                  Preview
                </Tab>
              </span>
            </div>
            {writing ? (
              <>
                <textarea
                  ref={area}
                  value={summary}
                  disabled={publishing}
                  onChange={(change) => setSummary(change.target.value)}
                  onPaste={attach.onPaste}
                  onDragOver={attach.onDragOver}
                  onDrop={attach.onDrop}
                  onKeyDown={mentions.onKeyDown}
                  onSelect={mentions.onSelect}
                  onBlur={mentions.onBlur}
                  rows={3}
                  placeholder="Leave a summary (markdown, optional with comments)."
                  className="selectable block min-h-[4.5rem] w-full resize-none rounded border border-separator bg-window px-2 py-1.5 font-sans text-sm leading-5 text-fg outline-none placeholder:text-subtle focus:border-accent/60"
                />
                {mentions.popover}
                {attachError && (
                  <p className="selectable mt-1.5 text-xs text-danger">{attachError}</p>
                )}
              </>
            ) : (
              <div className="min-h-[4.5rem] rounded border border-separator bg-window px-3 py-2">
                {preview?.body.trim() ? (
                  // Exactly as sent: with any comments that can only go into the summary.
                  <Markdown>{preview.body}</Markdown>
                ) : (
                  <p className="text-subtle">No summary.</p>
                )}
              </div>
            )}
          </section>

          <fieldset>
            <legend className="sr-only">Review outcome</legend>
            <div className="flex flex-wrap gap-2">
              {EVENTS.filter((choice) => choice === "comment" || !own).map((choice) => (
                <label
                  key={choice}
                  title={EVENT_HINT[choice]}
                  className={clsx(
                    "flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1",
                    event === choice ? "border-accent/60 bg-accent/10" : "border-separator",
                  )}
                >
                  <input
                    type="radio"
                    name={`review-event-${key}`}
                    className="accent-[rgb(var(--accent))]"
                    checked={event === choice}
                    disabled={publishing}
                    onChange={() => setEvent(choice)}
                  />
                  <span className="font-medium">{EVENT_LABEL[choice]}</span>
                </label>
              ))}
              {own && (
                <span className="self-center text-xs text-subtle">
                  Your own PR: GitHub only takes comments.
                </span>
              )}
            </div>
          </fieldset>

          <section aria-label="Comments to send">
            <h3 className="mb-1.5 text-xs font-semibold uppercase tracking-wide text-muted">
              {preview
                ? comments.length === 0
                  ? "No comments"
                  : `${plural(comments.length, "comment")} as they'll be sent`
                : "Comments"}
            </h3>
            {previewError && <p className="selectable text-danger">{previewError}</p>}
            {adopted && (
              <p
                className="mb-2 flex items-start gap-1.5 rounded-md border border-separator bg-surface px-2.5 py-1.5 text-xs"
                title={adoptedDetails(adopted)}
              >
                <MarkGithubIcon size={12} className="mt-0.5 shrink-0 text-muted" />
                <span>
                  {replacementNotice(adopted.comments)}{" "}
                  <span className="text-muted">
                    Its comments are in this review, marked “from github.com”.
                  </span>
                </span>
              </p>
            )}
            {!preview && !previewError ? (
              <p className="text-subtle">Loading…</p>
            ) : (
              <ol className="space-y-2">
                {comments.map((comment) => (
                  <li key={comment.draftId}>
                    <CommentPreview comment={comment} />
                  </li>
                ))}
              </ol>
            )}
          </section>

          {/* Queued replies, resolves and top-level comments (ticket 18). */}
          {preview && <OutboxPreview preview={preview} />}
        </div>

        {shown && (
          <Problem
            failure={shown}
            pr={pr}
            onMoved={(report) => {
              setFailure(null);
              onMoved(report);
            }}
            onTriage={onTriage}
            needsTriage={blocked?.code === "drafts_need_triage"}
          />
        )}

        <footer className="flex shrink-0 items-center gap-2 border-t border-separator px-4 py-2.5">
          <p className="min-w-0 flex-1 truncate text-xs text-muted" role="status">
            {publishing ? (
              <span className="text-fg">{progress ? progressText(progress) : "Publishing…"}</span>
            ) : offline ? (
              <>
                <span className="text-warning">You're offline. Drafts stay saved.</span>{" "}
                <button
                  type="button"
                  onClick={() => void core.syncNow().catch(() => {})}
                  className="rounded-sm text-accent hover:underline"
                  title="Sync now (⌘⇧R)"
                >
                  Check again
                </button>
              </>
            ) : preview ? (
              preview.startsReview ? (
                summaryLine(threads, comments.length - threads, event) + outboxSummary(preview)
              ) : (
                `No review: ${outboxSummary(preview).replace(/^ · /, "")}`
              )
            ) : null}
          </p>
          <span className="flex items-center gap-1 text-2xs text-subtle">
            <Kbd>⌘↵</Kbd> publish
          </span>
          <Button onClick={onClose} disabled={publishing} title="Cancel (Esc)">
            Cancel
          </Button>
          <Button
            variant="primary"
            disabled={!canPublish}
            onClick={() => void publish()}
            title={
              offline
                ? "You're offline. Drafts stay saved."
                : (blocked?.message ?? "Publish (⌘↵)")
            }
          >
            {publishing ? "Publishing…" : "Publish"}
          </Button>
        </footer>
      </div>
    </div>
  );
}

/** "3 threads, 1 in the summary · Comment". */
function summaryLine(threads: number, inSummary: number, event: ReviewEvent): string {
  const inBody = inSummary > 0 ? `, ${inSummary} in the summary` : "";
  return `${plural(threads, "thread")}${inBody} · ${EVENT_LABEL[event]}`;
}

/** One comment as it will be sent: where it goes, how, and its rendered body. */
function CommentPreview({ comment }: { comment: PreviewComment }) {
  const location = previewLocation(comment);
  return (
    <article className="rounded-md border border-separator bg-surface">
      <header className="flex items-center gap-2 border-b border-separator px-2.5 py-1 text-xs">
        <FileIcon size={12} className="shrink-0 text-subtle" />
        <span className="min-w-0 truncate font-mono" title={comment.path}>
          {comment.path}
        </span>
        <span className="shrink-0 text-muted">· {location}</span>
        <span className="ml-auto flex shrink-0 items-center gap-1">
          {comment.kind === "suggestion" && <Tag>Suggestion</Tag>}
          {comment.placement === "line" ? (
            <Tag>Line comment</Tag>
          ) : comment.placement === "file" ? (
            <Tag tone={comment.outsideDiff ? "warning" : "neutral"}>
              {comment.outsideDiff ? "File comment (outside the diff)" : "File comment"}
            </Tag>
          ) : comment.general ? (
            <Tag>In the summary (PR comment)</Tag>
          ) : (
            <Tag tone="warning">In the summary (file not in the diff)</Tag>
          )}
        </span>
      </header>
      <div className="px-3 py-2">
        <Markdown>{comment.body}</Markdown>
      </div>
    </article>
  );
}

/** Why publishing is refused or failed, with what can be done about it. */
function Problem({
  failure,
  pr,
  onMoved,
  onTriage,
  needsTriage,
}: {
  failure: PublishFailure;
  pr: FollowedPr;
  onMoved: (report: MoveReport) => void;
  onTriage: () => void;
  /** Drafts wait for triage (the preview says so), e.g. ones just imported from github.com. */
  needsTriage: boolean;
}) {
  // A failure that cleaned up after itself, or a pending review on github.com that changed (its
  // comments were just imported, ticket 19), is a warning; the rest need attention.
  const tone =
    failure.code === "publish_failed" || failure.code === "pending_review_changed"
      ? "border-warning/40 bg-warning/10"
      : "border-danger/30 bg-danger/[0.07]";
  return (
    <div
      role="alert"
      className={clsx("mx-4 mb-2 flex shrink-0 items-start gap-2 rounded-md border px-3 py-2", tone)}
    >
      <AlertIcon size={14} className="mt-0.5 shrink-0 text-warning" />
      <div className="selectable min-w-0 flex-1 space-y-1.5">
        <p>
          <RichText text={failure.message} />
        </p>
        {failure.movedTo && <MoveAction pr={pr} movedTo={failure.movedTo} onMoved={onMoved} />}
        {(failure.code === "drafts_need_triage" ||
          (failure.code === "pending_review_changed" && needsTriage)) && (
          <Button
            onClick={onTriage}
            title="Confirm, move, dismiss or convert them one at a time, then come back here"
          >
            Triage
          </Button>
        )}
      </div>
    </div>
  );
}

/**
 * "Move to `f00ba12`": fetches the revision first when no sync has yet, then moves the review
 * there. Moving re-anchors the drafts (ticket 16); when some need triage, the dialog hands over
 * to the triage flow and comes back once it's done (see `useReviewDialog`).
 */
function MoveAction({
  pr,
  movedTo,
  onMoved,
}: {
  pr: FollowedPr;
  movedTo: MovedTo;
  onMoved: (report: MoveReport) => void;
}) {
  const [moving, setMoving] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const move = async () => {
    setError(null);
    try {
      let revision = movedTo.revision;
      if (revision === null) {
        setMoving("Fetching…");
        await syncAndWait();
        const fresh = await core.followedPullRequest(pr.repositoryId, pr.number);
        const found =
          fresh.latest.headOid === movedTo.headOid &&
          fresh.latest.number !== fresh.pinnedRevision.number;
        if (!found) {
          throw new Error(
            `Reviewer couldn't fetch ${movedTo.name} yet. Check the sync status in the sidebar, then try again.`,
          );
        }
        revision = fresh.latest.number;
      }
      setMoving("Moving…");
      const report = await core.moveToRevision(pr.repositoryId, pr.number, revision);
      setMoving(null);
      onMoved(report);
    } catch (failure) {
      setMoving(null);
      setError(errorMessage(failure));
    }
  };

  return (
    <>
      <p className="text-muted">
        Moving carries your drafts over to <code className="font-mono">{movedTo.name}</code>. Any
        that can't be placed on their own go through triage first, then you're back here.
      </p>
      <div className="flex items-center gap-2">
        <Button disabled={moving !== null} onClick={() => void move()}>
          {moving ?? (
            <>
              Move to <span className="font-mono">{movedTo.name}</span>
            </>
          )}
        </Button>
        {error && <span className="text-danger">{error}</span>}
      </div>
    </>
  );
}

function Tag({ tone = "neutral", children }: { tone?: "neutral" | "warning"; children: ReactNode }) {
  return (
    <span
      className={clsx(
        "rounded px-1.5 py-px text-2xs font-medium",
        tone === "neutral" ? "bg-fg/[0.06] text-muted" : "bg-warning/15 text-warning",
      )}
    >
      {children}
    </span>
  );
}

function Tab({
  selected,
  onClick,
  children,
}: {
  selected: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      aria-pressed={selected}
      onClick={onClick}
      className={clsx(
        "h-5 rounded px-1.5 text-xs",
        selected ? "bg-fg/10 font-medium text-fg" : "text-muted hover:text-fg",
      )}
    >
      {children}
    </button>
  );
}
