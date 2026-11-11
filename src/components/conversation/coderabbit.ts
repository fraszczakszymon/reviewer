import type { ConversationItem } from "../../lib/core";

/** The hidden marker CodeRabbit puts at the top of its summary comments. */
const MARKER = "summarize by coderabbit.ai";

/**
 * Whether a conversation item is CodeRabbit's walkthrough: its big summary comment. It is a
 * top-level comment by a bot that carries CodeRabbit's auto-generated marker (the usual case), or,
 * failing that, a CodeRabbit-named bot whose comment has a "Walkthrough" heading.
 */
export function isCodeRabbitWalkthrough(item: ConversationItem): boolean {
  if (item.kind !== "comment" || !item.isBot) return false;
  if (item.body.toLowerCase().includes(MARKER)) return true;
  return /coderabbit/i.test(item.author ?? "") && /^#{1,6}\s*walkthrough\b/im.test(item.body);
}

/** The first walkthrough only: later ones (rare) read like any other comment. */
export function walkthroughId(items: ConversationItem[]): string | null {
  return items.find(isCodeRabbitWalkthrough)?.id ?? null;
}

/** The first line of text after the walkthrough's heading, for the collapsed state. */
export function walkthroughSummary(body: string): string {
  const match = /^#{1,6}\s*(Summary by CodeRabbit|Walkthrough)/im.exec(body);
  const afterHeading = match ? body.slice(match.index + match[0].length) : body;
  const line = afterHeading
    .replace(/<!--[\s\S]*?-->/g, "")
    .split("\n")
    .map((text) => text.replace(/[*_`#>]/g, "").trim())
    .find((text) => text.length > 0 && !text.startsWith("<"));
  return line ?? "";
}
