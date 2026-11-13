import clsx from "clsx";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import {
  core,
  type Conversation,
  type ConversationItem,
  type FollowedPr,
  type PullRequestThreads,
  type Thread,
} from "../../lib/core";
import { originLines } from "../threads/format";
import { PathLocation, ThreadCard } from "../threads/ThreadCard";
import { absoluteTime, relativeTime, useNow } from "../prs/format";
import { Badge } from "../ui";
import { isCodeRabbitWalkthrough, walkthroughId, walkthroughSummary } from "./coderabbit";
import "./conversation.css";
import { Markdown } from "./Markdown";
import { AddReaction, ReactionPills, onReactionsChanged, useReactions } from "./Reactions";
import { Avatar } from "../avatar/Avatar";
import { CheckCircleFillIcon, FileDiffIcon } from "@primer/octicons-react";
import { buildTimeline, isBotEntry } from "./timeline";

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
  useEffect(() => onReactionsChanged(() => setReloads((n) => n + 1)), []);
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

/** Reviews, comments and review threads (the description doesn't count), for the
 * Discussions tab's count. */
export function conversationCount(
  loaded: ConversationState,
  threads: PullRequestThreads | null,
): number | null {
  if (loaded.state !== "ready") return null;
  const items = loaded.conversation.items.filter((item) => item.kind !== "description").length;
  return items + (threads ? threads.placed.length + threads.outdated.length : 0);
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
 * The conversation of a followed PR as a full-height view (the Discussions tab), laid out like
 * GitHub's Conversation tab: top-level comments, review summaries and review threads in time
 * order, each thread under the review it came with and showing the code it was written on (see
 * `timeline.ts`). GitHub-flavoured markdown, bots marked, CodeRabbit's walkthrough collapsed and a
 * "Hide bots" filter. The description comes first unless `showDescription` is off (the Overview
 * tab shows it). Everything comes from the local cache; sync refreshes it.
 */
export function ConversationView({
  loaded,
  showDescription = true,
  threads = null,
  onReply,
  onShowInCode,
}: {
  loaded: ConversationState;
  showDescription?: boolean;
  /** The PR's review threads (placed and outdated); null while loading. */
  threads?: Thread[] | null;
  /** Reply on a thread (the outbox). */
  onReply?: (thread: Thread) => void;
  /** Goes to a thread in the Changes tab. */
  onShowInCode?: (thread: Thread) => void;
}) {
  const [hideBots, setHideBots] = useState(readHideBots);
  const online = useOnline();
  const now = useNow(30_000);
  const conversation = loaded.state === "ready" ? loaded.conversation : null;
  const items = conversation?.items ?? [];
  const description = showDescription
    ? items.find((item) => item.kind === "description")
    : undefined;
  const walkthrough = walkthroughId(items);
  const timeline = useMemo(() => buildTimeline(items, threads ?? []), [items, threads]);
  const shown = hideBots ? timeline.filter((entry) => !isBotEntry(entry)) : timeline;
  const hidden = timeline.length - shown.length;
  /** Threads whose folded state the reader flipped (resolved ones start folded). */
  const [flipped, setFlipped] = useState<ReadonlySet<string>>(() => new Set());
  const threadCards = (list: Thread[]) =>
    list.length > 0 && (
      <div className="space-y-2 px-4 pb-4">
        {list.map((thread) => (
          <ThreadCard
            key={thread.id}
            thread={thread}
            collapsed={thread.isResolved !== flipped.has(thread.id)}
            onToggle={() =>
              setFlipped((current) => {
                const next = new Set(current);
                if (next.has(thread.id)) next.delete(thread.id);
                else next.add(thread.id);
                return next;
              })
            }
            location={<PathLocation path={thread.origin.path} where={originLines(thread)} />}
            onReply={onReply}
            onShowInCode={onShowInCode}
            snippet
          />
        ))}
      </div>
    );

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
        <div className="mx-auto max-w-3xl px-4 py-5">
          {loaded.state === "loading" && <p className="text-muted">Loading…</p>}
          {loaded.state === "error" && <p className="text-danger">{loaded.message}</p>}
          {description && (
            <Entry item={description} now={now} collapsible={false} />
          )}
          {loaded.state === "ready" && shown.length === 0 && (
            <p className="text-muted">
              {hidden > 0 ? "Only bots have commented." : "No reviews or comments yet."}
            </p>
          )}
          <ol>
          {shown.map((entry, index) => (
            <TimelineItem
              key={entry.key}
              login={(entry.kind === "item" ? entry.item.author : entry.author) ?? "ghost"}
              last={index === shown.length - 1}
            >
              {entry.kind === "item" ? (
                <Entry
                  item={entry.item}
                  now={now}
                  collapsible={
                    entry.item.id === walkthrough && isCodeRabbitWalkthrough(entry.item)
                  }
                >
                  {threadCards(entry.threads)}
                </Entry>
              ) : (
                <section className="overflow-hidden rounded-xl bg-raised ring-1 ring-fg/[0.07]">
                  <header className="flex min-h-9 items-center gap-1.5 px-4 pb-2 pt-2.5 text-sm">
                    <span className="font-semibold">{entry.author ?? "ghost"}</span>
                    {entry.isBot && <span className="text-xs text-subtle">bot</span>}
                    <span className="text-muted">
                      reviewed ·{" "}
                      {entry.threads.length === 1
                        ? "1 comment"
                        : `${entry.threads.length} comments`}
                    </span>
                    <span className="text-subtle" title={absoluteTime(entry.at)}>
                      · {relativeTime(entry.at, now)}
                    </span>
                  </header>
                  {threadCards(entry.threads)}
                </section>
              )}
            </TimelineItem>
          ))}
          </ol>
        </div>
      </div>
    </section>
  );
}

/** What an entry's author did, as a few words after their name. */
function verbOf(item: ConversationItem): { text: string; icon?: ReactNode } {
  if (item.kind === "description") return { text: "opened this pull request" };
  if (item.kind === "comment") return { text: "commented" };
  switch (item.state) {
    case "APPROVED":
      return {
        text: "approved",
        icon: <CheckCircleFillIcon size={14} className="shrink-0 text-success" />,
      };
    case "CHANGES_REQUESTED":
      return {
        text: "requested changes",
        icon: <FileDiffIcon size={14} className="shrink-0 text-danger" />,
      };
    case "DISMISSED":
      return { text: "reviewed (dismissed)" };
    default:
      return { text: "reviewed" };
  }
}

/** One step of the timeline: the author's avatar on the rail, then the card. */
function TimelineItem({
  login,
  last,
  children,
}: {
  login: string;
  last: boolean;
  children: ReactNode;
}) {
  return (
    <li className="relative flex gap-3 pb-5">
      {!last && (
        <span aria-hidden="true" className="absolute bottom-0 left-4 top-10 w-px bg-fg/[0.08]" />
      )}
      <Avatar login={login} size={32} title="" className="relative shrink-0" />
      <div className="min-w-0 flex-1">{children}</div>
    </li>
  );
}

function Entry({
  item,
  now,
  collapsible,
  children,
}: {
  item: ConversationItem;
  now: number;
  /** CodeRabbit's walkthrough: one line until expanded. */
  collapsible: boolean;
  /** Under the body: a review's threads. */
  children?: ReactNode;
}) {
  const [expanded, setExpanded] = useState(false);
  const collapsed = collapsible && !expanded;
  const body = item.body.trim();
  const verb = verbOf(item);
  const reactions = useReactions(item.id, item.reactions);
  // As on GitHub: a review is reacted to through its summary, so one without text has none.
  const reactable = item.kind === "comment" || (item.kind === "review" && body.length > 0);

  return (
    <section
      className={clsx(
        "group/entry overflow-hidden rounded-xl bg-raised ring-1",
        item.kind === "description" ? "ring-accent/30" : "ring-fg/[0.07]",
      )}
    >
      <header className="flex min-h-9 items-center gap-1.5 px-4 pt-2.5 text-sm">
        <span className="font-semibold">{item.author ?? "ghost"}</span>
        {item.isBot && <span className="text-xs text-subtle">bot</span>}
        {verb.icon}
        <span className="text-muted">{verb.text}</span>
        {collapsible && <span className="text-muted">· walkthrough</span>}
        <span className="text-subtle" title={absoluteTime(item.at)}>
          · {relativeTime(item.at, now)}
        </span>
        <span className="ml-auto flex items-center gap-1">
          {reactable && reactions.shown.length === 0 && (
            <AddReaction
              state={reactions}
              className="opacity-0 transition-opacity focus-visible:opacity-100 group-hover/entry:opacity-100"
            />
          )}
          {collapsible && (
            <button
              type="button"
              className="text-xs text-accent hover:underline"
              aria-expanded={expanded}
              onClick={() => setExpanded(!expanded)}
            >
              {expanded ? "Collapse" : "Expand"}
            </button>
          )}
        </span>
      </header>
      {collapsed ? (
        <p className="truncate px-4 pb-3 text-muted">{walkthroughSummary(item.body)}</p>
      ) : body ? (
        <div className="px-4 pb-3 pt-1">
          <Markdown>{body}</Markdown>
        </div>
      ) : (
        <div className="pb-1.5" />
      )}
      {item.kind !== "description" && (
        <ReactionPills state={reactions} className="px-4 pb-3" />
      )}
      {children}
    </section>
  );
}
