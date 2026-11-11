/**
 * Top-level PR comments (ticket 18), at the bottom of the Discussions tab: the comments queued in
 * the outbox (dashed, with Edit, Delete and Send now), then the box to write one. **Queue**
 * (`⌘↵`) keeps it for your next publish, where it's posted after the review (W8); **Send now**
 * (`⌘⇧↵`) posts it right away and is disabled offline. The text is kept per PR while the tab is
 * hidden or the PR closed.
 */
import { CommentIcon } from "@primer/octicons-react";
import { useLayoutEffect, useRef, useState } from "react";
import { errorMessage, type FollowedPr, type OutboxItem } from "../../lib/core";
import { READ_ONLY_TITLE, useReadOnly } from "../../lib/githubAccess";
import { useOffline } from "../publish/online";
import { Button, Kbd } from "../ui";
import { OFFLINE_SEND_TITLE, submitKey } from "./format";
import { OutboxItemCard } from "./OutboxItemCard";
import { outboxActions } from "./store";

/** What's written in each PR's comment box. */
const written = new Map<string, string>();

export function TopLevelComments({ pr, items }: { pr: FollowedPr; items: OutboxItem[] | null }) {
  const key = `${pr.repositoryId}#${pr.number}`;
  const offline = useOffline();
  const readOnly = useReadOnly();
  const [body, setBodyState] = useState(() => written.get(key) ?? "");
  const [busy, setBusy] = useState<"queue" | "send" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  const queued = (items ?? []).filter((item) => item.kind === "comment");

  const setBody = (value: string) => {
    setBodyState(value);
    written.set(key, value);
  };

  useLayoutEffect(() => {
    const element = area.current;
    if (!element) return;
    element.style.height = "auto";
    const borders = element.offsetHeight - element.clientHeight;
    element.style.height = `${Math.min(element.scrollHeight + borders, 240)}px`;
  }, [body]);

  const submit = async (how: "queue" | "send") => {
    if (busy || !body.trim()) return;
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
      const item = { kind: "comment" as const, body };
      if (how === "queue") await outboxActions.queue(pr.repositoryId, pr.number, item);
      else await outboxActions.sendNow(pr.repositoryId, pr.number, item);
      setBody("");
      written.delete(key);
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(null);
    }
  };

  return (
    <section
      aria-label="Comment on the PR"
      className="shrink-0 border-t border-separator bg-surface/60"
    >
      <div className="mx-auto max-w-3xl space-y-2 px-4 py-3">
        {queued.length > 0 && (
          <ul className="max-h-[30vh] space-y-2 overflow-y-auto">
            {queued.map((item) => (
              <li key={item.id}>
                <OutboxItemCard item={item} offline={offline} />
              </li>
            ))}
          </ul>
        )}
        <div
          className="rounded-md border border-separator bg-raised p-2 focus-within:border-accent/50"
          onKeyDown={(event) => {
            const how = submitKey(event);
            if (!how) return;
            event.preventDefault();
            event.stopPropagation();
            void submit(how === "queue" ? "queue" : "send");
          }}
        >
          <textarea
            ref={area}
            value={body}
            onChange={(event) => setBody(event.target.value)}
            rows={2}
            placeholder="Comment on the PR (markdown). Queued comments are posted after your next review."
            className="selectable block min-h-[3rem] w-full resize-none rounded border border-separator bg-window px-2 py-1.5 font-sans text-sm leading-5 text-fg outline-none placeholder:text-subtle focus:border-accent/60"
          />
          {error && <p className="selectable mt-1.5 text-xs text-danger">{error}</p>}
          <div className="mt-2 flex items-center gap-2">
            <CommentIcon size={13} className="text-subtle" />
            <span className="text-xs text-muted">Top-level comment</span>
            <span className="ml-auto flex items-center gap-1 text-2xs text-subtle">
              <Kbd>⌘↵</Kbd> queue <Kbd>⌘⇧↵</Kbd> send now
            </span>
            <Button
              disabled={busy !== null || !body.trim() || offline || readOnly}
              title={
                readOnly
                  ? READ_ONLY_TITLE
                  : offline
                    ? OFFLINE_SEND_TITLE
                    : "Post it on GitHub right away (⌘⇧↵)"
              }
              onClick={() => void submit("send")}
            >
              {busy === "send" ? "Sending…" : "Send now"}
            </Button>
            <Button
              variant="primary"
              disabled={busy !== null || !body.trim()}
              title="Put it in the outbox: it's posted after your next review (⌘↵)"
              onClick={() => void submit("queue")}
            >
              {busy === "queue" ? "Queueing…" : "Queue"}
            </Button>
          </div>
        </div>
      </div>
    </section>
  );
}
