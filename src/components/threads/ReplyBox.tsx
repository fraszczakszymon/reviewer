/**
 * The reply box on a review thread (ticket 18): markdown with a preview, and "Resolve thread"
 * ("Unresolve thread" on a resolved one) to attach that action to the reply. **Queue** (`⌘↵`)
 * puts it in the outbox, to go out inside your next review; **Send now** (`⌘⇧↵`) posts it right
 * away and is disabled offline. `Esc` closes the box and keeps the text for the next time it
 * opens on this thread; Cancel drops it. The text lives outside the box, so it survives the
 * virtualized stream unmounting the card.
 */
import clsx from "clsx";
import { useMentions } from "../conversation/mentions";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { errorMessage, type Thread, type ThreadAction } from "../../lib/core";
import { Markdown } from "../conversation/Markdown";
import { AttachButton, useAttach } from "../conversation/attach";
import { READ_ONLY_TITLE, useReadOnly } from "../../lib/githubAccess";
import { OFFLINE_SEND_TITLE, actionFor, actionLabel, submitKey } from "../outbox/format";
import { Button, Kbd } from "../ui";

interface Draft {
  body: string;
  follow: boolean;
}

/** What's written in each thread's reply box, by thread id. */
const written = new Map<string, Draft>();

export function ReplyBox({
  thread,
  offline,
  onQueue,
  onSendNow,
  onClose,
}: {
  thread: Thread;
  /** GitHub looks unreachable: Send now is disabled. */
  offline: boolean;
  onQueue: (body: string, action: ThreadAction | null) => Promise<void>;
  onSendNow: (body: string, action: ThreadAction | null) => Promise<void>;
  /** Closes the box (the text is kept unless Cancel dropped it). */
  onClose: () => void;
}) {
  const readOnly = useReadOnly();
  const [draft, setDraft] = useState<Draft>(
    () => written.get(thread.id) ?? { body: "", follow: false },
  );
  const [preview, setPreview] = useState(false);
  const [busy, setBusy] = useState<"queue" | "send" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const area = useRef<HTMLTextAreaElement>(null);

  const action = actionFor(thread.isResolved);
  const canAct = thread.isResolved ? thread.viewerCanUnresolve : thread.viewerCanResolve;
  const attached: ThreadAction | null = canAct && draft.follow ? action : null;

  const change = (next: Draft) => {
    setDraft(next);
    written.set(thread.id, next);
  };
  /** Changes the box's text, from what it is when the change lands (attachments, `@`). */
  const editText = (edit: (text: string) => string) =>
    setDraft((current) => {
      const next = { ...current, body: edit(current.body) };
      written.set(thread.id, next);
      return next;
    });
  const attach = useAttach({
    area,
    update: editText,
    onError: setError,
  });
  // `@` suggestions (story 228).
  const mentions = useMentions({ area, update: editText });
  const adding = attach.adding > 0;

  useLayoutEffect(() => {
    const element = area.current;
    if (!element) return;
    element.style.height = "auto";
    const borders = element.offsetHeight - element.clientHeight;
    element.style.height = `${Math.min(element.scrollHeight + borders, 320)}px`;
  }, [draft.body, preview]);

  // Take focus when opened, unless another box or field is being typed in.
  useEffect(() => {
    const element = area.current;
    const current = document.activeElement;
    if (!element || (current instanceof HTMLElement && isTextField(current))) return;
    element.focus();
    element.setSelectionRange(element.value.length, element.value.length);
  }, []);

  const submit = async (how: "queue" | "send") => {
    if (busy || !draft.body.trim() || adding) return;
    if (how === "send" && readOnly) {
      setError(READ_ONLY_TITLE);
      return;
    }
    if (how === "send" && offline) {
      setError(OFFLINE_SEND_TITLE);
      return;
    }
    setBusy(how);
    setError(null);
    try {
      await (how === "queue" ? onQueue : onSendNow)(draft.body, attached);
      written.delete(thread.id);
      onClose();
    } catch (failure) {
      setError(errorMessage(failure));
      setBusy(null);
    }
  };

  return (
    <div
      className="rounded-md border border-accent/50 bg-surface shadow-sm"
      onKeyDown={(event) => {
        const key = submitKey(event);
        if (key) {
          event.preventDefault();
          event.stopPropagation();
          void submit(key === "queue" ? "queue" : "send");
        } else if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          onClose();
        }
      }}
    >
      <div className="flex items-center gap-2 border-b border-separator px-2 py-1 text-xs">
        <span className="font-medium text-fg">Reply</span>
        <span className="ml-auto flex shrink-0 items-center gap-0.5">
          <Tab selected={!preview} onClick={() => setPreview(false)}>
            Write
          </Tab>
          <Tab selected={preview} onClick={() => setPreview(true)}>
            Preview
          </Tab>
        </span>
      </div>
      <div className="p-2">
        {preview ? (
          <div className="min-h-[4.5rem] px-1 text-sm">
            {draft.body.trim() ? (
              <Markdown>{draft.body}</Markdown>
            ) : (
              <p className="text-subtle">Nothing to preview.</p>
            )}
          </div>
        ) : (
          <textarea
            ref={area}
            value={draft.body}
            onChange={(event) => change({ ...draft, body: event.target.value })}
            onPaste={attach.onPaste}
            onDragOver={attach.onDragOver}
            onDrop={attach.onDrop}
            onKeyDown={mentions.onKeyDown}
            onSelect={mentions.onSelect}
            onBlur={mentions.onBlur}
            rows={3}
            placeholder="Reply (markdown). Queued replies go out inside your next review."
            className="selectable block min-h-[4.5rem] w-full resize-none rounded border border-separator bg-window px-2 py-1.5 font-sans text-sm leading-5 text-fg outline-none placeholder:text-subtle focus:border-accent/60"
          />
        )}
        {mentions.popover}
        {error && <p className="selectable mt-1.5 text-xs text-danger">{error}</p>}
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <AttachButton attach={attach} />
          {canAct && (
            <label
              className="flex items-center gap-1.5 text-xs text-muted"
              title={`After the reply is posted, ${action} the thread`}
            >
              <input
                type="checkbox"
                className="accent-[rgb(var(--accent))]"
                checked={draft.follow}
                onChange={(event) => change({ ...draft, follow: event.target.checked })}
              />
              {actionLabel(action)}
            </label>
          )}
          <span className="ml-auto flex items-center gap-1 text-2xs text-subtle">
            <Kbd>⌘↵</Kbd> queue <Kbd>⌘⇧↵</Kbd> send now
          </span>
          <Button
            title="Cancel (Esc)"
            onClick={() => {
              written.delete(thread.id);
              onClose();
            }}
          >
            Cancel
          </Button>
          <Button
            disabled={busy !== null || !draft.body.trim() || offline || readOnly || adding}
            title={
              readOnly
                ? READ_ONLY_TITLE
                : offline
                  ? OFFLINE_SEND_TITLE
                  : "Send now (⌘⇧↵)"
            }
            onClick={() => void submit("send")}
          >
            {busy === "send" ? "Sending…" : "Send now"}
          </Button>
          <Button
            variant="primary"
            disabled={busy !== null || !draft.body.trim() || adding}
            title={adding ? "Wait until the file is added" : "Queue (⌘↵)"}
            onClick={() => void submit("queue")}
          >
            {busy === "queue" ? "Queueing…" : "Queue"}
          </Button>
        </div>
      </div>
    </div>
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

function isTextField(element: HTMLElement): boolean {
  return (
    element.isContentEditable ||
    element instanceof HTMLTextAreaElement ||
    (element instanceof HTMLInputElement &&
      ["text", "search", "email", "url", "password", "number"].includes(element.type))
  );
}
