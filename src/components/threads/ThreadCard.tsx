/**
 * A published review thread (ticket 14): solid border, avatars, bot badges, markdown, relative
 * times and links to GitHub, so it reads apart from local drafts (dashed, labelled "Draft").
 * Resolved threads start collapsed to one line; a probable placement carries a subtle "moved"
 * hint.
 *
 * The outbox (ticket 18, `ThreadOutbox.tsx`): pass `onReply` and the card shows a Reply button
 * (and `r` opens the same box). Under the PR view's `ThreadOutboxContext` it also shows what's
 * queued on the thread (dashed, like drafts), the reply box while it's open (the card unfolds
 * for it), and Resolve / Unresolve (`⌘`-click: now).
 */
import clsx from "clsx";
import {
  CheckCircleFillIcon,
  CheckCircleIcon,
  ChevronRightIcon,
  CodeIcon,
  CommentDiscussionIcon,
  LinkExternalIcon,
  ReplyIcon,
} from "@primer/octicons-react";
import { useContext, useState, type MouseEvent, type ReactNode } from "react";
import {
  core,
  errorMessage,
  type OutboxItem,
  type Thread,
  type ThreadAction,
  type ThreadComment,
} from "../../lib/core";
import { Avatar } from "../avatar/Avatar";
import "../conversation/conversation.css";
import { popUpMenu, type MenuEntry } from "../diff/codeLinks";
import { copyText } from "../pr/CopyChip";
import { Markdown } from "../conversation/Markdown";
import { AddReaction, ReactionPills, useReactions } from "../conversation/Reactions";
import { OutboxItemCard } from "../outbox/OutboxItemCard";
import { outboxActions } from "../outbox/store";
import { absoluteTime, relativeTime, useNow } from "../prs/format";
import { excerpt, movedHint, threadLocation } from "./format";
import { ReplyBox } from "./ReplyBox";
import { DiffHunkSnippet } from "./Snippet";
import { ThreadOutboxContext, type ThreadOutbox } from "./ThreadOutbox";

export function ThreadCard({
  thread,
  collapsed: folded,
  onToggle,
  location,
  extra,
  onReply,
  onShowInCode,
  snippet = false,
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
  /** Shows the code it was written on above the comments (away from the diff: Discussions). */
  snippet?: boolean;
  /** Away from the diff (Discussions): goes to the thread in the Changes tab. */
  onShowInCode?: (thread: Thread) => void;
}) {
  const now = useNow(30_000);
  const [first, ...replies] = thread.comments;
  const newCount = thread.comments.filter((c) => c.isNew).length;
  const fit = thread.position.kind === "placed" ? thread.position.fit : null;

  // The outbox (ticket 18): what's queued here, and the reply box.
  const outbox = useContext(ThreadOutboxContext);
  const pending = outbox?.itemsFor(thread.id) ?? [];
  const queuedReplies = pending.filter((item) => item.kind === "reply");
  const queuedAction = queuedActionOf(pending);
  const replying = outbox?.isReplying(thread.id) ?? false;
  // Replying unfolds the card.
  const collapsed = folded && !replying;
  const notice = outbox?.noticeFor(thread.id) ?? null;
  const canReply = !!onReply && thread.viewerCanReply && !replying;
  const canResolve =
    !!outbox && (thread.isResolved ? thread.viewerCanUnresolve : thread.viewerCanResolve);

  // Right-click: go to the code, or copy the link to the thread's first comment.
  const onContextMenu = (event: MouseEvent<HTMLDivElement>) => {
    const url = thread.comments[0]?.url;
    if (!onShowInCode && !url) return;
    event.preventDefault();
    event.stopPropagation();
    const entries: (MenuEntry | null)[] = [];
    if (onShowInCode) entries.push({ text: "Show in Changes", action: () => onShowInCode(thread) });
    if (url) {
      entries.push({ text: "Copy Link to Comment", action: () => void copyText(url) });
      entries.push({ text: "Open on GitHub", action: () => void core.openUrl(url).catch(() => {}) });
    }
    void popUpMenu({ x: event.clientX, y: event.clientY }, entries).catch(() => {});
  };

  const statusHints = [
    thread.isOutdated
      ? { text: "outdated", title: "GitHub marks it outdated: the commented lines changed since it was written" }
      : null,
    fit?.kind === "probable"
      ? { text: "moved", title: movedHint(thread, fit.reason, fit.confidence) }
      : null,
  ].filter((hint): hint is { text: string; title: string } => hint !== null);

  return (
    <div
      data-thread-id={thread.id}
      onContextMenu={onContextMenu}
      className={clsx(
        "group/thread overflow-hidden rounded-lg bg-raised ring-1",
        thread.isResolved ? "ring-fg/[0.07]" : "ring-fg/[0.14]",
      )}
    >
      <div
        role="button"
        tabIndex={0}
        aria-expanded={!collapsed}
        className="cursor-pointer select-none px-2.5 py-1.5 text-xs hover:bg-fg/[0.025]"
        onClick={onToggle}
        onKeyDown={(event) => {
          if (event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            onToggle();
          }
        }}
      >
        {/* Where it is, and its state, on one line. */}
        <div className="flex min-h-5 items-center gap-1.5">
          <ChevronRightIcon
            size={12}
            className={clsx("shrink-0 text-subtle transition-transform", !collapsed && "rotate-90")}
          />
          {thread.isResolved ? (
            <span title={thread.resolvedBy ? `Resolved by ${thread.resolvedBy}` : "Resolved"}>
              <CheckCircleFillIcon size={12} className="shrink-0 text-success" />
            </span>
          ) : (
            <CommentDiscussionIcon size={12} className="shrink-0 text-muted" />
          )}
          <span className="flex min-w-0 font-medium text-muted">
            {location ?? threadLocation(thread)}
          </span>
          {statusHints.map((hint) => (
            <span key={hint.text} className="shrink-0 text-subtle" title={hint.title}>
              · {hint.text}
            </span>
          ))}
          {extra}
          {onShowInCode && (
            <button
              type="button"
              aria-label="Show in Changes"
              title="Show in Changes: the code this thread is on"
              className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-subtle opacity-0 transition-opacity hover:bg-fg/10 hover:text-fg focus-visible:opacity-100 group-hover/thread:opacity-100"
              onClick={(event) => {
                event.stopPropagation();
                onShowInCode(thread);
              }}
            >
              <CodeIcon size={12} />
            </button>
          )}
          <span className="ml-auto flex shrink-0 items-center gap-1.5 pl-2">
            {queuedReplies.length > 0 && (
              <QueuedChip title="Goes out inside your next review, or with Send now">
                {queuedReplies.length === 1
                  ? "1 queued reply"
                  : `${queuedReplies.length} queued replies`}
              </QueuedChip>
            )}
            {queuedAction && (
              <QueuedChip title="Applied once your next review is submitted">
                {queuedAction.action === "resolve" ? "Resolve queued" : "Unresolve queued"}
              </QueuedChip>
            )}
            {newCount > 0 && (
              <span className="rounded bg-accent/15 px-1 text-2xs font-semibold text-accent">
                {newCount} new
              </span>
            )}
          </span>
        </div>
        {/* Folded: who started it and how it begins, then how long it is. */}
        {collapsed && first && (
          <div className="mt-1 flex min-h-5 items-center gap-1.5 pl-[18px]">
            <Author comment={first} size={14} />
            <span className="min-w-0 flex-1 truncate text-muted">{excerpt(first.body)}</span>
            <span className="shrink-0 pl-2 text-subtle">
              {replies.length > 0 &&
                `${replies.length} ${replies.length === 1 ? "reply" : "replies"} · `}
              <span title={absoluteTime(lastComment(thread).createdAt)}>
                {relativeTime(lastComment(thread).createdAt, now)}
              </span>
            </span>
          </div>
        )}
      </div>
      {!collapsed && (
        <div>
          {snippet && thread.diffHunk && (
            <div className="px-2.5 pb-1">
              <DiffHunkSnippet hunk={thread.diffHunk} lines={rangeLength(thread)} />
            </div>
          )}
          {thread.comments.map((comment, index) => (
            <Comment key={comment.id} comment={comment} now={now} reply={index > 0} />
          ))}
          {outbox && queuedReplies.length > 0 && (
            <div className="space-y-1.5 border-t border-separator/70 px-3 py-2">
              {queuedReplies.map((item) => (
                <OutboxItemCard key={item.id} item={item} offline={outbox.offline} />
              ))}
            </div>
          )}
          {outbox && notice && (
            <div className="flex items-start gap-2 border-t border-separator/70 px-3 py-1.5 text-xs text-warning">
              <p className="selectable min-w-0 flex-1">{notice}</p>
              <button
                type="button"
                className="shrink-0 text-muted hover:text-fg"
                onClick={() => outbox.dismissNotice(thread.id)}
              >
                Dismiss
              </button>
            </div>
          )}
          {outbox && replying && (
            <div className="border-t border-separator/70 px-3 py-2">
              <ReplyBox
                thread={thread}
                offline={outbox.offline}
                onQueue={(body, action) => outbox.queueReply(thread, body, action)}
                onSendNow={(body, action) => outbox.sendReply(thread, body, action)}
                onClose={() => outbox.closeReply(thread.id)}
              />
            </div>
          )}
          {(canReply || canResolve) && (
            <div className="flex items-center justify-end gap-1 border-t border-fg/[0.06] px-2 py-1">
              {outbox && canResolve && (
                <ResolveControl thread={thread} outbox={outbox} queued={queuedAction} />
              )}
              {canReply && onReply && (
                <button
                  type="button"
                  className="inline-flex h-6 items-center gap-1 rounded px-1.5 text-xs font-medium text-muted hover:bg-fg/10 hover:text-fg"
                  title="Reply (r)"
                  onClick={() => onReply(thread)}
                >
                  <ReplyIcon size={12} />
                  Reply
                </button>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/** The resolve or unresolve queued on a thread: on its own, else the one following a reply. */
function queuedActionOf(
  pending: OutboxItem[],
): { action: ThreadAction; item: OutboxItem; standalone: boolean } | null {
  let found: { action: ThreadAction; item: OutboxItem; standalone: boolean } | null = null;
  // Oldest first: the last one queued wins, as when they're sent.
  for (const item of pending) {
    if (item.action) found = { action: item.action, item, standalone: item.kind === "resolveAction" };
  }
  return found;
}

function QueuedChip({ title, children }: { title: string; children: ReactNode }) {
  return (
    <span
      className="rounded border border-dashed border-accent/70 px-1 text-2xs font-medium text-accent"
      title={title}
    >
      {children}
    </span>
  );
}

/**
 * Resolve / Unresolve: a click queues it for your next publish, `⌘`-click applies it on GitHub
 * now (offline, it's queued either way). A queued action shows with Undo instead; one following
 * a queued reply is changed by editing that reply.
 */
function ResolveControl({
  thread,
  outbox,
  queued,
}: {
  thread: Thread;
  outbox: ThreadOutbox;
  queued: ReturnType<typeof queuedActionOf>;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async (work: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  };

  const errorText = error && (
    <span className="selectable mr-auto min-w-0 truncate text-xs text-danger" title={error}>
      {error}
    </span>
  );
  if (queued) {
    return (
      <>
        {errorText}
        <span className="text-xs text-accent">
          {queued.action === "resolve" ? "Resolve queued" : "Unresolve queued"}
          {!queued.standalone && " with your reply"}
        </span>
        {queued.standalone && (
          <button
            type="button"
            disabled={busy}
            className="h-6 rounded px-1.5 text-xs font-medium text-muted hover:bg-fg/10 hover:text-fg disabled:opacity-50"
            title="Take it out of the outbox"
            onClick={() => void run(() => outboxActions.remove(queued.item.id))}
          >
            Undo
          </button>
        )}
      </>
    );
  }
  const action: ThreadAction = thread.isResolved ? "unresolve" : "resolve";
  const label = action === "resolve" ? "Resolve" : "Unresolve";
  return (
    <>
      {errorText}
      <button
        type="button"
        disabled={busy}
        className="inline-flex h-6 items-center gap-1 rounded px-1.5 text-xs font-medium text-muted hover:bg-fg/10 hover:text-fg disabled:opacity-50"
        title={
          outbox.offline
            ? `${label} when you publish your review (offline or read-only: ⌘-click queues it too)`
            : `${label} when you publish your review · ⌘-click to ${action} on GitHub now`
        }
        onClick={(event) => {
          const now = event.metaKey && !outbox.offline;
          void run(() => outbox.resolve(thread, action, now));
        }}
      >
        <CheckCircleIcon size={12} />
        {busy ? `${label}…` : label}
      </button>
    </>
  );
}

function lastComment(thread: Thread): ThreadComment {
  return thread.comments[thread.comments.length - 1];
}

function Author({ comment, size }: { comment: ThreadComment; size: number }) {
  const login = comment.author ?? "ghost";
  return (
    <span className="flex min-w-0 items-center gap-1.5">
      <Avatar login={login} avatarUrl={comment.avatarUrl} size={size} title="" />
      <span className="min-w-0 truncate font-semibold text-fg" title={login}>
        {login}
      </span>
      {comment.isBot && <span className="shrink-0 font-normal text-subtle">bot</span>}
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
  const reactions = useReactions(comment.id, comment.reactions);
  return (
    <div className={clsx("group/comment px-3 py-2.5", reply && "border-t border-fg/[0.06]")}>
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
        <span className="ml-auto" />
        {reactions.shown.length === 0 && (
          <AddReaction
            state={reactions}
            className="h-5 w-5 opacity-0 transition-opacity focus-visible:opacity-100 group-hover/comment:opacity-100"
          />
        )}
        {comment.url && (
          <button
            type="button"
            className="inline-flex h-5 w-5 items-center justify-center rounded text-subtle opacity-0 transition-opacity hover:bg-fg/10 hover:text-fg focus-visible:opacity-100 group-hover/comment:opacity-100"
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
      <ReactionPills state={reactions} className="mt-1.5 pl-[26px]" />
    </div>
  );
}

/** How many lines a thread covers where it was written (1 for a one-line or file thread). */
function rangeLength(thread: Thread): number {
  const { startLine, endLine } = thread.origin;
  return startLine !== null && endLine !== null ? endLine - startLine + 1 : 1;
}

/**
 * Where a thread was written, on one line: the directory gives way (ellipsis), the file name and
 * the line never do; the whole path on hover.
 */
export function PathLocation({ path, where }: { path: string; where: string }) {
  const cut = path.lastIndexOf("/");
  const dir = cut >= 0 ? path.slice(0, cut + 1) : "";
  const name = cut >= 0 ? path.slice(cut + 1) : path;
  return (
    <span className="flex min-w-0 items-baseline font-mono" title={`${path} · ${where}`}>
      {dir && <span className="min-w-0 truncate text-subtle">{dir}</span>}
      <span className="shrink-0">{name}</span>
      <span className="shrink-0 whitespace-pre font-sans"> · {where}</span>
    </span>
  );
}
