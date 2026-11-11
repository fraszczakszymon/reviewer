/**
 * A published review thread (ticket 14): solid border, avatars, bot badges, markdown, relative
 * times and links to GitHub, so it reads apart from local drafts (dashed, labelled "Draft").
 * Resolved threads start collapsed to one line; a probable placement carries a subtle "moved"
 * hint. Replying comes with the outbox (ticket 18): pass `onReply` and the card shows a Reply
 * button.
 */
import clsx from "clsx";
import {
  ChevronRightIcon,
  CommentDiscussionIcon,
  LinkExternalIcon,
  ReplyIcon,
} from "@primer/octicons-react";
import type { ReactNode } from "react";
import { core, type Thread, type ThreadComment } from "../../lib/core";
import { Avatar } from "../avatar/Avatar";
import "../conversation/conversation.css";
import { Markdown } from "../conversation/Markdown";
import { absoluteTime, relativeTime, useNow } from "../prs/format";
import { Badge } from "../ui";
import { excerpt, movedHint, threadLocation } from "./format";

export function ThreadCard({
  thread,
  collapsed,
  onToggle,
  location,
  extra,
  onReply,
}: {
  thread: Thread;
  collapsed: boolean;
  onToggle: () => void;
  /** Overrides where the card says it is (the Outdated section names the original path). */
  location?: ReactNode;
  /** More chips in the header (the Outdated section's reason). */
  extra?: ReactNode;
  /** Ticket 18's hook: shows a Reply button. */
  onReply?: (thread: Thread) => void;
}) {
  const now = useNow(30_000);
  const [first, ...replies] = thread.comments;
  const newCount = thread.comments.filter((c) => c.isNew).length;
  const fit = thread.position.kind === "placed" ? thread.position.fit : null;

  return (
    <div
      data-thread-id={thread.id}
      className={clsx(
        "rounded-md border bg-raised shadow-[0_1px_2px_rgb(0_0_0/0.04)]",
        thread.isResolved ? "border-separator" : "border-fg/20",
      )}
    >
      <div
        role="button"
        tabIndex={0}
        aria-expanded={!collapsed}
        className="flex min-h-7 cursor-pointer select-none flex-wrap items-center gap-x-2 gap-y-1 rounded-md px-2 py-1 text-xs hover:bg-fg/[0.03]"
        onClick={onToggle}
        onKeyDown={(event) => {
          if (event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            onToggle();
          }
        }}
      >
        <ChevronRightIcon
          size={12}
          className={clsx("shrink-0 text-subtle transition-transform", !collapsed && "rotate-90")}
        />
        <CommentDiscussionIcon size={12} className="shrink-0 text-muted" />
        <span className="font-medium text-muted">{location ?? threadLocation(thread)}</span>
        {thread.isResolved && (
          <span title={thread.resolvedBy ? `Resolved by ${thread.resolvedBy}` : "Resolved"}>
            <Badge tone="success">Resolved</Badge>
          </span>
        )}
        {thread.isOutdated && (
          <span title="GitHub marks it outdated: the commented lines changed since it was written">
            <Badge>Outdated</Badge>
          </span>
        )}
        {fit?.kind === "probable" && (
          <span
            className="rounded border border-dashed border-warning/50 px-1 text-2xs font-medium text-warning"
            title={movedHint(thread, fit.reason, fit.confidence)}
          >
            moved
          </span>
        )}
        {extra}
        {collapsed && first && (
          <span className="flex min-w-0 flex-1 items-center gap-1.5">
            <Author comment={first} size={14} />
            <span className="min-w-0 truncate text-muted">{excerpt(first.body)}</span>
          </span>
        )}
        <span className="ml-auto flex shrink-0 items-center gap-1.5 text-subtle">
          {newCount > 0 && (
            <span className="rounded bg-accent/15 px-1 text-2xs font-semibold text-accent">
              {newCount} new
            </span>
          )}
          {collapsed && replies.length > 0 && (
            <span>
              {replies.length} {replies.length === 1 ? "reply" : "replies"}
            </span>
          )}
          {collapsed && first && (
            <span title={absoluteTime(lastComment(thread).createdAt)}>
              {relativeTime(lastComment(thread).createdAt, now)}
            </span>
          )}
        </span>
      </div>
      {!collapsed && (
        <div className="border-t border-separator">
          {thread.comments.map((comment, index) => (
            <Comment key={comment.id} comment={comment} now={now} reply={index > 0} />
          ))}
          {onReply && thread.viewerCanReply && (
            <div className="flex justify-end border-t border-separator px-2 py-1">
              <button
                type="button"
                className="inline-flex h-6 items-center gap-1 rounded px-1.5 text-xs font-medium text-muted hover:bg-fg/10 hover:text-fg"
                onClick={() => onReply(thread)}
              >
                <ReplyIcon size={12} />
                Reply
              </button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function lastComment(thread: Thread): ThreadComment {
  return thread.comments[thread.comments.length - 1];
}

function Author({ comment, size }: { comment: ThreadComment; size: number }) {
  const login = comment.author ?? "ghost";
  return (
    <span className="flex shrink-0 items-center gap-1.5">
      <Avatar login={login} avatarUrl={comment.avatarUrl} size={size} title="" />
      <span className="font-semibold text-fg">{login}</span>
      {comment.isBot && <Badge>bot</Badge>}
    </span>
  );
}

function Comment({
  comment,
  now,
  reply,
}: {
  comment: ThreadComment;
  now: number;
  reply: boolean;
}) {
  return (
    <div className={clsx("px-3 py-2", reply && "border-t border-separator/70")}>
      <div className="flex items-center gap-2 text-xs">
        <Author comment={comment} size={18} />
        <span className="text-muted" title={absoluteTime(comment.createdAt)}>
          {relativeTime(comment.createdAt, now)}
        </span>
        {comment.isNew && (
          <span
            className="h-1.5 w-1.5 shrink-0 rounded-full bg-accent"
            title="New since you last opened this PR"
            aria-label="New"
          />
        )}
        {comment.isMinimized && <span className="text-subtle">hidden on GitHub</span>}
        {comment.url && (
          <button
            type="button"
            className="ml-auto inline-flex h-5 w-5 items-center justify-center rounded text-subtle hover:bg-fg/10 hover:text-fg"
            title="Open on GitHub"
            aria-label="Open on GitHub"
            onClick={(event) => {
              event.stopPropagation();
              void core.openUrl(comment.url).catch(() => {});
            }}
          >
            <LinkExternalIcon size={12} />
          </button>
        )}
      </div>
      <div className={clsx("mt-1 pl-[26px] text-sm", comment.isMinimized && "opacity-60")}>
        <Markdown>{comment.body}</Markdown>
      </div>
    </div>
  );
}
