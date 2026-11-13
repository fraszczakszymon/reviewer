import type { FollowedPr, OutboxItem, PullRequestThreads, Thread } from "../../lib/core";
import { ConversationView, type ConversationState } from "../conversation/ConversationPanel";
import { TopLevelComments } from "../outbox/CommentBox";

/**
 * The Discussions tab, like GitHub's Conversation tab: review summaries, top-level comments and
 * review threads (each under its review, with the code it was written on; bots marked, the
 * CodeRabbit walkthrough collapsed, "Hide resolved" and "Hide bots"), and at the bottom the box for a top-level
 * comment, with the ones queued in the outbox (ticket 18). The description lives on the Overview
 * tab.
 */
export function DiscussionsTab({
  pr,
  loaded,
  threads,
  onReply,
  onShowInCode,
  outbox,
  active,
}: {
  pr: FollowedPr;
  /** The tab is shown in the PR view in front: its shortcuts are on. */
  active: boolean;
  loaded: ConversationState;
  /** The PR's review threads; null while loading. */
  threads: PullRequestThreads | null;
  onReply: (thread: Thread) => void;
  /** Goes to a thread in the Changes tab. */
  onShowInCode: (thread: Thread) => void;
  /** The PR's queued outbox items; null while loading. */
  outbox: OutboxItem[] | null;
}) {
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="min-h-0 flex-1">
        <ConversationView
          loaded={loaded}
          showDescription={false}
          threads={threads ? [...threads.placed, ...threads.outdated] : null}
          onReply={onReply}
          onShowInCode={onShowInCode}
          active={active}
        />
      </div>
      <TopLevelComments pr={pr} items={outbox} />
    </div>
  );
}
