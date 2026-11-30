/**
 * One queued outbox item (ticket 18, story 209): a reply, a resolve action, a top-level comment or
 * a reaction, drawn like a draft (dashed border) so it reads as not yet on GitHub. Edit, Delete and
 * Send now work in place; editing a reply also changes the resolve or unresolve that follows it. A
 * reaction has nothing to edit.
 */
import clsx from "clsx";
import { useMentions } from "../conversation/mentions";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { errorMessage, type OutboxItem, type ThreadAction } from "../../lib/core";
import { READ_ONLY_TITLE, useReadOnly } from "../../lib/githubAccess";
import { Markdown } from "../conversation/Markdown";
import { excerpt } from "../threads/format";
import { Button, Kbd } from "../ui";
import {
  OFFLINE_SEND_TITLE,
  actionFor,
  actionLabel,
  followsText,
  itemLabel,
  reactionText,
  subjectPlace,
  submitKey,
  threadPlace,
} from "./format";
import { outboxActions } from "./store";
import { AttachButton, useAttach } from "../conversation/attach";

export function OutboxItemCard({
  item,
  offline,
  context = false,
  extra,
}: {
  item: OutboxItem;
  /** GitHub looks unreachable: Send now is disabled. */
  offline: boolean;
  /** Away from the thread (the outbox list): say which thread it's about. */
  context?: boolean;
  /** More buttons (the outbox list's "Show"). */
  extra?: ReactNode;
}) {
  const [editing, setEditing] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    if (!confirming) return;
    const timer = window.setTimeout(() => setConfirming(false), 3000);
    return () => window.clearTimeout(timer);
  }, [confirming]);

  const remove = () => {
    if (!confirming) {
      setConfirming(true);
      return;
    }
    setConfirming(false);
    outboxActions.remove(item).catch((failure) => setError(errorMessage(failure)));
  };

  const readOnly = useReadOnly();
  const sendNow = async () => {
    if (sending || offline || readOnly) return;
    setSending(true);
    setError(null);
    try {
      const sent = await outboxActions.sendItemNow(item);
      // Still here only when the reply went out but its resolve didn't.
      if (sent.partial) setNotice(sent.partial);
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setSending(false);
    }
  };

  if (editing) {
    return <ItemEditor item={item} onDone={() => setEditing(false)} />;
  }

  return (
    <div
      data-outbox-item={item.id}
      className="rounded-md border border-dashed border-accent/60 bg-accent/[0.04]"
    >
      <div className="flex min-h-7 flex-wrap items-center gap-x-2 gap-y-1 px-2 py-1 text-xs">
        <span className="rounded border border-dashed border-accent/70 px-1 text-2xs font-semibold uppercase tracking-wide text-accent">
          {itemLabel(item)}
        </span>
        {item.kind === "reply" && item.action && (
          <span className="text-muted">{followsText(item.action)}</span>
        )}
        {item.kind === "reaction" && <ReactionWhat item={item} />}
        {extra}
        <span className="ml-auto flex shrink-0 items-center gap-0.5">
          {(item.kind === "reply" || item.kind === "comment") && (
            <CardButton onClick={() => setEditing(true)}>Edit</CardButton>
          )}
          <CardButton destructive danger={confirming} onClick={remove}>
            {confirming ? "Delete?" : "Delete"}
          </CardButton>
          <CardButton
            disabled={offline || readOnly || sending}
            title={
              readOnly
                ? READ_ONLY_TITLE
                : offline
                  ? OFFLINE_SEND_TITLE
                  : "Post it on GitHub right away"
            }
            onClick={() => void sendNow()}
          >
            {sending ? "Sending…" : "Send now"}
          </CardButton>
        </span>
      </div>
      {context && <ItemContext item={item} />}
      {item.body !== null && (
        <div className={clsx("px-3 pb-2 text-sm", context && "max-h-40 overflow-hidden")}>
          <Markdown>{item.body}</Markdown>
        </div>
      )}
      {notice && <p className="selectable px-3 pb-2 text-xs text-warning">{notice}</p>}
      {error && <p className="selectable px-3 pb-2 text-xs text-danger">{error}</p>}
    </div>
  );
}

/** "Adds your 👍" / "Takes back your 👍". */
function ReactionWhat({ item }: { item: OutboxItem }) {
  const { emoji, name, verb } = reactionText(item);
  return (
    <span className="text-muted" title={name}>
      {verb} <span className="text-[13px] leading-none">{emoji}</span>
    </span>
  );
}

/** Which thread (or for a reaction, which comment) an item is about, when it's shown away from
 * it. */
function ItemContext({ item }: { item: OutboxItem }) {
  if (item.kind === "comment") {
    return <p className="px-3 pb-1 text-xs text-muted">Top-level comment on the PR</p>;
  }
  if (item.kind === "reaction") {
    if (!item.subject) {
      return (
        <p className="px-3 pb-1 text-xs text-warning">
          The last sync didn't find this comment on GitHub any more.
        </p>
      );
    }
    const said = excerpt(item.subject.body);
    return (
      <p className="truncate px-3 pb-1 text-xs text-muted" title={item.subject.body}>
        On {subjectPlace(item.subject)}
        {said && <span>: {said}</span>}
      </p>
    );
  }
  if (!item.thread) {
    return (
      <p className="px-3 pb-1 text-xs text-warning">
        The last sync didn't find this thread on GitHub any more.
      </p>
    );
  }
  const first = excerpt(item.thread.body);
  return (
    <p className="truncate px-3 pb-1 text-xs text-muted" title={item.thread.body}>
      <span className="font-mono">{threadPlace(item.thread)}</span>
      {item.thread.isResolved && " · resolved"}
      {first && (
        <>
          {" · "}
          <span className="font-medium text-fg/80">{item.thread.author ?? "ghost"}</span>: {first}
        </>
      )}
    </p>
  );
}

/** Editing a queued item in place: its text, and for a reply the action that follows it. */
function ItemEditor({ item, onDone }: { item: OutboxItem; onDone: () => void }) {
  const [body, setBody] = useState(item.body ?? "");
  const resolved = item.thread?.isResolved ?? false;
  const [follow, setFollow] = useState(item.action !== null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  const attach = useAttach({ area, update: setBody, onError: setError });
  // `@` suggestions (story 228).
  const mentions = useMentions({ area, update: setBody });
  const adding = attach.adding > 0;

  useLayoutEffect(() => {
    const element = area.current;
    if (!element) return;
    element.style.height = "auto";
    const borders = element.offsetHeight - element.clientHeight;
    element.style.height = `${Math.min(element.scrollHeight + borders, 320)}px`;
  }, [body]);

  useEffect(() => {
    const element = area.current;
    element?.focus();
    element?.setSelectionRange(element.value.length, element.value.length);
  }, []);

  const action: ThreadAction | null =
    item.kind === "reply" && follow ? (item.action ?? actionFor(resolved)) : null;

  const save = async () => {
    if (busy || !body.trim() || adding) return;
    setBusy(true);
    setError(null);
    try {
      await outboxActions.update(item.id, { body, action });
      onDone();
    } catch (failure) {
      setError(errorMessage(failure));
      setBusy(false);
    }
  };

  return (
    <div
      className="rounded-md border border-accent/50 bg-surface p-2 shadow-sm"
      onKeyDown={(event) => {
        if (submitKey(event) === "queue") {
          event.preventDefault();
          event.stopPropagation();
          void save();
        } else if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          onDone();
        }
      }}
    >
      <p className="mb-1.5 text-xs font-medium">Edit {itemLabel(item).toLowerCase()}</p>
      <textarea
        ref={area}
        value={body}
        onChange={(event) => setBody(event.target.value)}
        onPaste={attach.onPaste}
        onDragOver={attach.onDragOver}
        onDrop={attach.onDrop}
        onKeyDown={mentions.onKeyDown}
        onSelect={mentions.onSelect}
        onBlur={mentions.onBlur}
        rows={3}
        className="selectable block min-h-[4.5rem] w-full resize-none rounded border border-separator bg-window px-2 py-1.5 font-sans text-sm leading-5 text-fg outline-none placeholder:text-subtle focus:border-accent/60"
      />
      {mentions.popover}
      {error && <p className="selectable mt-1.5 text-xs text-danger">{error}</p>}
      <div className="mt-2 flex items-center gap-2">
        <AttachButton attach={attach} />
        {item.kind === "reply" && (
          <label className="flex items-center gap-1.5 text-xs text-muted">
            <input
              type="checkbox"
              className="accent-[rgb(var(--accent))]"
              checked={follow}
              onChange={(event) => setFollow(event.target.checked)}
            />
            {actionLabel(item.action ?? actionFor(resolved))}
          </label>
        )}
        <span className="ml-auto flex items-center gap-1 text-2xs text-subtle">
          <Kbd>⌘↵</Kbd> save <Kbd>Esc</Kbd> cancel
        </span>
        <Button onClick={onDone}>Cancel</Button>
        <Button
          variant="primary"
          disabled={busy || !body.trim() || adding}
          onClick={() => void save()}
        >
          {busy ? "Saving…" : adding ? "Adding…" : "Update"}
        </Button>
      </div>
    </div>
  );
}

function CardButton({
  danger = false,
  destructive = false,
  disabled = false,
  title,
  onClick,
  children,
}: {
  /** Armed: the next click deletes. */
  danger?: boolean;
  /** It deletes: red. */
  destructive?: boolean;
  disabled?: boolean;
  title?: string;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      title={title}
      onClick={(event) => {
        event.stopPropagation();
        onClick();
      }}
      className={clsx(
        "h-6 rounded px-1.5 text-xs font-medium disabled:opacity-50",
        danger
          ? "bg-danger/15 text-danger"
          : destructive
            ? "text-danger hover:bg-danger/10"
            : "text-muted hover:bg-fg/10 hover:text-fg",
      )}
    >
      {children}
    </button>
  );
}
