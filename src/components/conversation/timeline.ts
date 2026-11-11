/**
 * The Discussions timeline, as GitHub's Conversation tab lays it out: top-level comments, review
 * summaries and **review threads**, oldest first. A thread shows under the review its first
 * comment came with (replies to it from later reviews stay in the thread). A review that only
 * carried inline comments has no summary, so the core leaves it out of the conversation; its
 * threads still show, under a header made from their first comments ("alice reviewed").
 */
import type { ConversationItem, Thread } from "../../lib/core";

export type TimelineEntry =
  /** A top-level comment, or a review with a summary or a verdict, with its threads. */
  | { kind: "item"; key: string; at: string; item: ConversationItem; threads: Thread[] }
  /** A review known only by its threads (inline comments, no summary). */
  | {
      kind: "threads";
      key: string;
      at: string;
      author: string | null;
      isBot: boolean;
      url: string;
      threads: Thread[];
    };

function firstAt(thread: Thread): string {
  return thread.comments[0]?.createdAt ?? "";
}

/** `items` (without the description) and `threads` as one timeline, oldest first. */
export function buildTimeline(
  items: readonly ConversationItem[],
  threads: readonly Thread[],
): TimelineEntry[] {
  const reviews = new Map<string, Thread[]>();
  for (const item of items) if (item.kind === "review") reviews.set(item.id, []);
  /** Threads whose review isn't in the conversation, by that review (or by thread). */
  const orphans = new Map<string, Thread[]>();
  const sorted = [...threads].sort(
    (a, b) => firstAt(a).localeCompare(firstAt(b)) || a.id.localeCompare(b.id),
  );
  for (const thread of sorted) {
    const review = thread.comments[0]?.reviewId ?? null;
    const known = review !== null ? reviews.get(review) : undefined;
    if (known) {
      known.push(thread);
      continue;
    }
    const key = review ?? `thread:${thread.id}`;
    const list = orphans.get(key);
    if (list) list.push(thread);
    else orphans.set(key, [thread]);
  }

  const entries: TimelineEntry[] = [];
  for (const item of items) {
    if (item.kind === "description") continue;
    entries.push({
      kind: "item",
      key: `${item.kind}-${item.id}`,
      at: item.at,
      item,
      threads: item.kind === "review" ? (reviews.get(item.id) ?? []) : [],
    });
  }
  for (const [key, group] of orphans) {
    const first = group[0].comments[0];
    entries.push({
      kind: "threads",
      key: `threads-${key}`,
      at: firstAt(group[0]),
      author: first?.author ?? null,
      isBot: first?.isBot ?? false,
      url: first?.url ?? "",
      threads: group,
    });
  }
  return entries.sort((a, b) => a.at.localeCompare(b.at) || a.key.localeCompare(b.key));
}

/** Whether an entry is a bot's ("Hide bots"). */
export function isBotEntry(entry: TimelineEntry): boolean {
  return entry.kind === "item" ? entry.item.isBot : entry.isBot;
}
