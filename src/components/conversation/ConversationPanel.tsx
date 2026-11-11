import clsx from "clsx";
import { useEffect, useState } from "react";
import { core, type Conversation, type ConversationItem, type FollowedPr } from "../../lib/core";
import { absoluteTime, relativeTime, useNow } from "../prs/format";
import { Badge } from "../ui";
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

const CHANGED = "reviewer:conversation-changed";

/** The core refreshed a conversation outside a sync (a comment sent now, ticket 18). */
export function notifyConversationChanged() {
  window.dispatchEvent(new Event(CHANGED));
}

/** The cached conversation of a followed PR; reloads after a sync touched the PR. */
export function useConversation(pr: FollowedPr): ConversationState {
  const [loaded, setLoaded] = useState<ConversationState>({ state: "loading" });
  const [reloads, setReloads] = useState(0);
  useEffect(() => {
    const reload = () => setReloads((n) => n + 1);
    window.addEventListener(CHANGED, reload);
    return () => window.removeEventListener(CHANGED, reload);
  }, []);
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
  }, [pr.repositoryId, pr.number, pr.lastSyncedAt, pr.updatedAt, reloads]);
  return loaded;
}

/** Reviews and comments (the description doesn't count), for the Discussions tab's count. */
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
 * The conversation of a followed PR as a full-height view (the Discussions tab): review
 * summaries and top-level comments in time order, as GitHub-flavoured markdown, with bots marked,
 * CodeRabbit's walkthrough collapsed and a "Hide bots" filter. The description comes first unless
 * `showDescription` is off (the Overview tab shows it). Everything comes from the local cache;
 * sync refreshes it.
 */
export function ConversationView({
  loaded,
  showDescription = true,
}: {
  loaded: ConversationState;
  showDescription?: boolean;
}) {
  const [hideBots, setHideBots] = useState(readHideBots);
  const online = useOnline();
  const now = useNow(30_000);
  const conversation = loaded.state === "ready" ? loaded.conversation : null;
  const items = (conversation?.items ?? []).filter(
    (item) => showDescription || item.kind !== "description",
  );
  const walkthrough = walkthroughId(items);
  const shown = hideBots
    ? items.filter((item) => !(item.isBot && item.kind !== "description"))
    : items;
  const hidden = items.length - shown.length;

  return (
    <section aria-label="Discussions" className="flex h-full min-h-0 flex-col">
      <div className="flex h-9 shrink-0 items-center gap-2 border-b border-separator px-4 text-xs text-muted">
        {!online && <Badge tone="warning">Offline</Badge>}
        <span title={conversation?.fetchedAt ? absoluteTime(conversation.fetchedAt) : undefined}>
          {conversation?.fetchedAt
            ? `${online ? "Last synced" : "Showing the cached conversation from"} ${relativeTime(conversation.fetchedAt, now)}`
            : "Not synced yet"}
        </span>
        {hidden > 0 && (
          <span>
            · {hidden} bot {hidden === 1 ? "item" : "items"} hidden
          </span>
        )}
        <label className="ml-auto flex items-center gap-1.5">
          <input
            type="checkbox"
            className="accent-[rgb(var(--accent))]"
            checked={hideBots}
            onChange={(event) => {
              setHideBots(event.target.checked);
              saveHideBots(event.target.checked);
            }}
          />
          Hide bots
        </label>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto max-w-3xl space-y-3 p-4">
          {loaded.state === "loading" && <p className="text-muted">Loading…</p>}
          {loaded.state === "error" && <p className="text-danger">{loaded.message}</p>}
          {loaded.state === "ready" && shown.length === 0 && (
            <p className="text-muted">
              {hidden > 0 ? "Only bots have commented." : "No reviews or comments yet."}
            </p>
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
      </div>
    </section>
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
