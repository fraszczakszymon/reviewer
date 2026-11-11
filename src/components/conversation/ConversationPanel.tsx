import clsx from "clsx";
import { useEffect, useState } from "react";
import { core, type Conversation, type ConversationItem, type FollowedPr } from "../../lib/core";
import { absoluteTime, relativeTime, useNow } from "../prs/format";
import { Badge, IconButton } from "../ui";
import { isCodeRabbitWalkthrough, walkthroughId, walkthroughSummary } from "./coderabbit";
import "./conversation.css";
import { Markdown } from "./Markdown";

const HIDE_BOTS_KEY = "reviewer.conversation.hideBots";

function readHideBots(): boolean {
  try {
    return window.localStorage.getItem(HIDE_BOTS_KEY) === "1";
  } catch {
    return false;
  }
}

function saveHideBots(hide: boolean) {
  try {
    window.localStorage.setItem(HIDE_BOTS_KEY, hide ? "1" : "0");
  } catch {
    // Storage unavailable: the choice just won't persist.
  }
}

export type ConversationState =
  | { state: "loading" }
  | { state: "ready"; conversation: Conversation }
  | { state: "error"; message: string };

/** The cached conversation of a followed PR; reloads after a sync touched the PR. */
export function useConversation(pr: FollowedPr): ConversationState {
  const [loaded, setLoaded] = useState<ConversationState>({ state: "loading" });
  useEffect(() => {
    let current = true;
    core.conversation(pr.repositoryId, pr.number).then(
      (conversation) => current && setLoaded({ state: "ready", conversation }),
      (error: { message?: string }) =>
        current &&
        setLoaded({
          state: "error",
          message: error?.message ?? "Couldn't load the conversation.",
        }),
    );
    return () => {
      current = false;
    };
  }, [pr.repositoryId, pr.number, pr.lastSyncedAt, pr.updatedAt]);
  return loaded;
}

/** Reviews and comments (the description doesn't count), for the toggle's badge. */
export function conversationCount(loaded: ConversationState): number | null {
  return loaded.state === "ready"
    ? loaded.conversation.items.filter((item) => item.kind !== "description").length
    : null;
}

function useOnline(): boolean {
  const [online, setOnline] = useState(() => navigator.onLine);
  useEffect(() => {
    const update = () => setOnline(navigator.onLine);
    window.addEventListener("online", update);
    window.addEventListener("offline", update);
    return () => {
      window.removeEventListener("online", update);
      window.removeEventListener("offline", update);
    };
  }, []);
  return online;
}

/**
 * The conversation of a followed PR as a right-hand drawer over the diff: description, review
 * summaries and top-level comments in time order, as GitHub-flavoured markdown. Everything comes
 * from the local cache; sync refreshes it.
 */
export function ConversationPanel({
  loaded,
  onClose,
}: {
  loaded: ConversationState;
  onClose: () => void;
}) {
  const [hideBots, setHideBots] = useState(readHideBots);
  const online = useOnline();
  const now = useNow(30_000);
  const conversation = loaded.state === "ready" ? loaded.conversation : null;
  const items = conversation?.items ?? [];
  const walkthrough = walkthroughId(items);
  const shown = hideBots
    ? items.filter((item) => !(item.isBot && item.kind !== "description"))
    : items;
  const hidden = items.length - shown.length;

  return (
    <aside
      aria-label="Conversation"
      className="absolute inset-y-0 right-0 z-30 flex w-[34rem] max-w-[90%] flex-col border-l border-separator bg-window shadow-2xl"
    >
      <header className="flex items-center gap-2 border-b border-separator px-3 py-1.5">
        <h2 className="text-base font-semibold">Conversation</h2>
        <label className="ml-auto flex items-center gap-1.5 text-sm text-muted">
          <input
            type="checkbox"
            checked={hideBots}
            onChange={(event) => {
              setHideBots(event.target.checked);
              saveHideBots(event.target.checked);
            }}
          />
          Hide bots
        </label>
        <IconButton label="Close (⌘⇧C)" onClick={onClose}>
          <span aria-hidden="true">✕</span>
        </IconButton>
      </header>
      <div className="flex items-center gap-2 border-b border-separator px-3 py-1 text-xs text-muted">
        {!online && <Badge tone="warning">Offline</Badge>}
        <span title={conversation?.fetchedAt ? absoluteTime(conversation.fetchedAt) : undefined}>
          {conversation?.fetchedAt
            ? `${online ? "Last synced" : "Showing the cached conversation from"} ${relativeTime(conversation.fetchedAt, now)}`
            : "Not synced yet"}
        </span>
        {hidden > 0 && (
          <span className="ml-auto">
            {hidden} bot {hidden === 1 ? "item" : "items"} hidden
          </span>
        )}
      </div>
      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-3">
        {loaded.state === "loading" && <p className="text-muted">Loading…</p>}
        {loaded.state === "error" && <p className="text-danger">{loaded.message}</p>}
        {loaded.state === "ready" && shown.length === 0 && (
          <p className="text-muted">Nothing here yet.</p>
        )}
        {shown.map((item) => (
          <Entry
            key={`${item.kind}-${item.id}`}
            item={item}
            now={now}
            collapsible={item.id === walkthrough && isCodeRabbitWalkthrough(item)}
          />
        ))}
      </div>
    </aside>
  );
}

const REVIEW_STATE: Record<
  NonNullable<ConversationItem["state"]>,
  { label: string; tone: "neutral" | "success" | "warning" }
> = {
  APPROVED: { label: "Approved", tone: "success" },
  CHANGES_REQUESTED: { label: "Requested changes", tone: "warning" },
  COMMENTED: { label: "Commented", tone: "neutral" },
  DISMISSED: { label: "Dismissed", tone: "neutral" },
};

function Entry({
  item,
  now,
  collapsible,
}: {
  item: ConversationItem;
  now: number;
  /** CodeRabbit's walkthrough: one line until expanded. */
  collapsible: boolean;
}) {
  const [expanded, setExpanded] = useState(false);
  const collapsed = collapsible && !expanded;
  const review = item.state ? REVIEW_STATE[item.state] : null;
  const body = item.body.trim();

  return (
    <section
      className={clsx(
        "rounded-lg border bg-raised",
        item.kind === "description" ? "border-accent/40" : "border-separator",
      )}
    >
      <header className="flex flex-wrap items-center gap-1.5 px-3 py-1.5 text-sm">
        <span className="font-semibold">{item.author ?? "ghost"}</span>
        {item.isBot && <Badge>bot</Badge>}
        {item.kind === "description" && <Badge tone="accent">Description</Badge>}
        {review && <Badge tone={review.tone}>{review.label}</Badge>}
        {collapsible && <Badge>Walkthrough</Badge>}
        <span className="text-muted" title={absoluteTime(item.at)}>
          {relativeTime(item.at, now)}
        </span>
        {collapsible && (
          <button
            type="button"
            className="ml-auto text-accent hover:underline"
            aria-expanded={expanded}
            onClick={() => setExpanded(!expanded)}
          >
            {expanded ? "Collapse" : "Expand"}
          </button>
        )}
      </header>
      {collapsed ? (
        <p className="truncate px-3 pb-2 text-muted">{walkthroughSummary(item.body)}</p>
      ) : (
        body && (
          <div className="border-t border-separator px-3 py-2">
            <Markdown>{body}</Markdown>
          </div>
        )
      )}
    </section>
  );
}
