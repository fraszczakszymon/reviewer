import type { FollowedPr, OutboxItem } from "../../lib/core";
import { ConversationView, type ConversationState } from "../conversation/ConversationPanel";
import { TopLevelComments } from "../outbox/CommentBox";

/**
 * The Discussions tab: review summaries and top-level comments (bots marked, the CodeRabbit
 * walkthrough collapsed, "Hide bots"), and at the bottom the box for a top-level comment, with
 * the ones queued in the outbox (ticket 18). The description lives on the Overview tab.
 */
export function DiscussionsTab({
  pr,
  loaded,
  outbox,
}: {
  pr: FollowedPr;
  loaded: ConversationState;
  /** The PR's queued outbox items; null while loading. */
  outbox: OutboxItem[] | null;
}) {
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="min-h-0 flex-1">
        <ConversationView loaded={loaded} showDescription={false} />
      </div>
      <TopLevelComments pr={pr} items={outbox} />
    </div>
  );
}
