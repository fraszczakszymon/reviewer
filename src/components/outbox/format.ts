import type { OutboxItem, OutboxThread, ReactionSubject, ThreadAction } from "../../lib/core";
import { EMOJI } from "../conversation/Reactions";
import { describeLines } from "../drafts/format";

/** "Queued reply", "Queued resolve", "Queued comment", "Queued reaction". */
export function itemLabel(item: OutboxItem): string {
  switch (item.kind) {
    case "reply":
      return "Queued reply";
    case "resolveAction":
      return item.action === "unresolve" ? "Queued unresolve" : "Queued resolve";
    case "comment":
      return "Queued comment";
    case "reaction":
      return "Queued reaction";
  }
}

/** "👍" and "adds" / "takes back": what a queued reaction does. */
export function reactionText(item: OutboxItem): { emoji: string; name: string; verb: string } {
  const known = item.reaction ? EMOJI[item.reaction] : null;
  return {
    emoji: known?.emoji ?? "?",
    name: known?.name ?? "reaction",
    verb: item.reacted === false ? "Takes back your" : "Adds your",
  };
}

/** "alice's comment", "bob's review", "carol's comment on src/app.py · line 21". */
export function subjectPlace(subject: ReactionSubject): string {
  const who = `${subject.author ?? "ghost"}'s`;
  switch (subject.kind) {
    case "review":
      return `${who} review`;
    case "comment":
      return `${who} comment on the PR`;
    case "threadComment":
      return subject.thread ? `${who} comment on ${threadPlace(subject.thread)}` : `${who} comment`;
  }
}

/** "src/app.py · line 21": where the thread an item is about was written. */
export function threadPlace(thread: OutboxThread): string {
  const { origin } = thread;
  const where =
    origin.side === null || origin.endLine === null
      ? "file comment"
      : describeLines(origin.side, origin.startLine ?? origin.endLine, origin.endLine);
  return `${origin.path} · ${where}`;
}

/** The action a reply box's checkbox attaches: resolve an open thread, unresolve a resolved one. */
export function actionFor(resolved: boolean): ThreadAction {
  return resolved ? "unresolve" : "resolve";
}

/** "Resolve thread" / "Unresolve thread". */
export function actionLabel(action: ThreadAction): string {
  return action === "resolve" ? "Resolve thread" : "Unresolve thread";
}

/** "resolves the thread" / "unresolves the thread", after a reply. */
export function followsText(action: ThreadAction): string {
  return action === "resolve" ? "then resolves the thread" : "then unresolves the thread";
}

/** Whether a keyboard event is ⌘↵ (queue) or ⌘⇧↵ (send now). */
export function submitKey(event: {
  key: string;
  metaKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  ctrlKey: boolean;
}): "queue" | "sendNow" | null {
  if (event.key !== "Enter" || !event.metaKey || event.altKey || event.ctrlKey) return null;
  return event.shiftKey ? "sendNow" : "queue";
}

export const OFFLINE_SEND_TITLE = "You're offline: Send now needs GitHub. Queue it instead.";
