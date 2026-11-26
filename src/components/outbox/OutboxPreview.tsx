/**
 * The outbox in the review dialog's preview (ticket 18, story 209), in the order it's sent: queued
 * replies inside the review (after its threads), then, once it's submitted, resolve actions,
 * top-level comments and reactions. Without drafts, replies or a summary there's no review at all,
 * and only the actions, comments and reactions go out.
 */
import { CheckCircleIcon, CommentIcon, ReplyIcon } from "@primer/octicons-react";
import type { ReactNode } from "react";
import type { OutboxItem, PreviewResolution, PublishPreview } from "../../lib/core";
import { Markdown } from "../conversation/Markdown";
import { plural } from "../publish/format";
import { excerpt } from "../threads/format";
import { reactionText, subjectPlace, threadPlace } from "./format";

function count(n: number, one: string, many: string): string {
  return `${n} ${n === 1 ? one : many}`;
}

/** " · 1 reply, 2 resolves, 1 PR comment" for the dialog's footer; "" when nothing's queued. */
export function outboxSummary(preview: PublishPreview): string {
  const parts = [
    preview.replies.length > 0 && count(preview.replies.length, "reply", "replies"),
    preview.resolutions.length > 0 && plural(preview.resolutions.length, "resolve"),
    preview.topLevelComments.length > 0 && plural(preview.topLevelComments.length, "PR comment"),
    preview.reactions.length > 0 && plural(preview.reactions.length, "reaction"),
  ].filter(Boolean);
  return parts.length > 0 ? ` · ${parts.join(", ")}` : "";
}

export function OutboxPreview({ preview }: { preview: PublishPreview }) {
  const { replies, resolutions, topLevelComments, reactions } = preview;
  if (replies.length + resolutions.length + topLevelComments.length + reactions.length === 0) {
    return null;
  }
  return (
    <section aria-label="Outbox to send" className="space-y-3">
      {replies.length > 0 && (
        <Group title={`${count(replies.length, "queued reply", "queued replies")}, inside the review`}>
          {replies.map((item) => (
            <li key={item.id}>
              <ReplyPreview item={item} />
            </li>
          ))}
        </Group>
      )}
      {resolutions.length > 0 && (
        <Group
          title={`${plural(resolutions.length, "resolve action")}, ${preview.startsReview ? "after the review" : "without a review"}`}
        >
          {resolutions.map((resolution) => (
            <li key={`${resolution.itemId}-${resolution.threadId}`}>
              <ResolutionPreview resolution={resolution} />
            </li>
          ))}
        </Group>
      )}
      {topLevelComments.length > 0 && (
        <Group
          title={`${plural(topLevelComments.length, "top-level comment")}, ${preview.startsReview ? "after the review" : "without a review"}`}
        >
          {topLevelComments.map((item) => (
            <li key={item.id}>
              <article className="rounded-md border border-dashed border-accent/60 bg-surface">
                <header className="flex items-center gap-2 border-b border-separator px-2.5 py-1 text-xs text-muted">
                  <CommentIcon size={12} className="shrink-0 text-subtle" />
                  Comment on the PR
                </header>
                <div className="px-3 py-2">
                  <Markdown>{item.body ?? ""}</Markdown>
                </div>
              </article>
            </li>
          ))}
        </Group>
      )}
      {reactions.length > 0 && (
        <Group
          title={`${plural(reactions.length, "reaction")}, ${preview.startsReview ? "after the review" : "without a review"}`}
        >
          {reactions.map((item) => (
            <li key={item.id}>
              <ReactionPreview item={item} />
            </li>
          ))}
        </Group>
      )}
    </section>
  );
}

function ReactionPreview({ item }: { item: OutboxItem }) {
  const { emoji, name, verb } = reactionText(item);
  const said = item.subject ? excerpt(item.subject.body) : null;
  return (
    <div className="flex items-center gap-2 rounded-md border border-dashed border-accent/60 bg-surface px-2.5 py-1 text-xs">
      <span className="shrink-0 text-[13px] leading-none" title={name}>
        {emoji}
      </span>
      <span className="shrink-0 font-medium">{verb.replace(/ your$/, "")}</span>
      {item.subject ? (
        <span className="min-w-0 truncate" title={item.subject.body}>
          {subjectPlace(item.subject)}
          {said && <span className="text-muted">: {said}</span>}
        </span>
      ) : (
        <span className="text-warning">a comment the last sync didn't find</span>
      )}
    </div>
  );
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div>
      <h3 className="mb-1.5 text-xs font-semibold uppercase tracking-wide text-muted">{title}</h3>
      <ol className="space-y-2">{children}</ol>
    </div>
  );
}

function ThreadName({ item }: { item: Pick<OutboxItem, "thread"> }) {
  if (!item.thread) {
    return <span className="text-warning">a thread the last sync didn't find</span>;
  }
  const first = excerpt(item.thread.body);
  return (
    <span className="min-w-0 truncate" title={item.thread.body}>
      <span className="font-mono">{threadPlace(item.thread)}</span>
      {first && (
        <span className="text-muted">
          {" · "}
          {item.thread.author ?? "ghost"}: {first}
        </span>
      )}
    </span>
  );
}

function ReplyPreview({ item }: { item: OutboxItem }) {
  return (
    <article className="rounded-md border border-dashed border-accent/60 bg-surface">
      <header className="flex items-center gap-2 border-b border-separator px-2.5 py-1 text-xs">
        <ReplyIcon size={12} className="shrink-0 text-subtle" />
        <ThreadName item={item} />
        {item.action && (
          <span className="ml-auto shrink-0 rounded bg-fg/[0.06] px-1.5 py-px text-2xs font-medium text-muted">
            then {item.action}s
          </span>
        )}
      </header>
      <div className="px-3 py-2">
        <Markdown>{item.body ?? ""}</Markdown>
      </div>
    </article>
  );
}

function ResolutionPreview({ resolution }: { resolution: PreviewResolution }) {
  return (
    <div className="flex items-center gap-2 rounded-md border border-dashed border-accent/60 bg-surface px-2.5 py-1 text-xs">
      <CheckCircleIcon size={12} className="shrink-0 text-subtle" />
      <span className="shrink-0 font-medium">
        {resolution.action === "resolve" ? "Resolve" : "Unresolve"}
      </span>
      <ThreadName item={resolution} />
      {resolution.followsReply && (
        <span className="ml-auto shrink-0 text-subtle">with your reply</span>
      )}
    </div>
  );
}
